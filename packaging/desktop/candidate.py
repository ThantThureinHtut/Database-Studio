#!/usr/bin/env python3
"""Prepare a checked desktop QA package from the current native build."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[2]
NOTICES = {
    "LICENSE-LUCIDE": ROOT / "packaging/macos/LICENSE-LUCIDE",
    "LICENSE-SYNTAX": ROOT / "packaging/macos/LICENSE-SYNTAX",
    "LICENSE-JETBRAINS-MONO": ROOT / "assets/fonts/OFL.txt",
    "NOTICE-DATABASE-LOGOS.md": ROOT / "assets/database-logos/NOTICE.md",
    "NOTICE-THEMES": ROOT / "assets/themes/NOTICE.txt",
}
LICENSE_FILES = {**NOTICES, "LICENSE": ROOT / "LICENSE"}
THEME_FILES = {
    f"themes/bearded/{name}": ROOT / "assets/themes/bearded" / name
    for name in ("catalog.json", "LICENSE", "NOTICE.txt", "upstream-source.tar.gz")
}
TARGETS = ("macos-arm64", "macos-x86_64", "ubuntu-amd64", "windows-x64")


def output(*args, cwd=ROOT):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def sha256(path):
    checksum = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(block)
    return checksum.hexdigest()


def verify_mac(app, arch, version):
    resources = {**THEME_FILES, "LICENSE-GPUI-KIT": ROOT / "vendor/gpui-kit/LICENSE-APACHE"}
    expected = {
        "Contents/MacOS/datastudio", "Contents/Info.plist",
        "Contents/Resources/DataStudio.icns", "Contents/_CodeSignature/CodeResources",
        *("Contents/Resources/" + resource for resource in (*NOTICES, *resources)),
    }
    paths = list(app.rglob("*"))
    allowed_dirs = {str(parent) for name in expected for parent in Path(name).parents if parent != Path(".")}
    actual = {p.relative_to(app).as_posix() for p in paths}
    if (app.name != "DataStudio.app" or actual != expected | allowed_dirs
            or any(p.is_symlink() for p in [app, *paths])
            or any(not (app / name).is_file() for name in expected)):
        raise ValueError("Expected the native DataStudio bundle with its executable, icon and notices")
    binary = app / "Contents/MacOS/datastudio"
    with (app / "Contents/Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    if (info["CFBundleExecutable"] != "datastudio" or info["CFBundleIdentifier"] != "local.datastudio.desktop"
            or info["CFBundleShortVersionString"] != version.partition("+")[0].partition("-")[0]
            or info.get("DataStudioVersion") != version or info["LSMinimumSystemVersion"] != "15.0"
            or output("xcrun", "lipo", "-archs", binary) != arch):
        raise ValueError("Unexpected candidate identity, minimum macOS version, version or architecture")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    for name, source in resources.items():
        if sha256(app / "Contents/Resources" / name) != sha256(source):
            raise ValueError("App resource differs from the source: " + name)
    return sha256(binary)


def package_mac(app, archive, work, arch, version):
    binary_hash = verify_mac(app, arch, version)
    subprocess.run(["ditto", "-c", "-k", "--norsrc", "--keepParent", app, archive], check=True)
    with zipfile.ZipFile(archive, "a", compression=zipfile.ZIP_DEFLATED) as package:
        package.write(ROOT / "LICENSE", "LICENSE")
    extracted = work / "unpacked"
    subprocess.run(["ditto", "-x", "-k", archive, extracted], check=True)
    if sha256(extracted / "LICENSE") != sha256(ROOT / "LICENSE"):
        raise ValueError("Archived project license differs from the source")
    if verify_mac(extracted / "DataStudio.app", arch, version) != binary_hash:
        raise ValueError("Archived Mac executable differs from the signed input")
    return binary_hash


def verify_pe(binary):
    with binary.open("rb") as stream:
        header = stream.read(64)
        if len(header) != 64 or header[:2] != b"MZ":
            raise ValueError("Expected a Windows executable")
        stream.seek(struct.unpack_from("<I", header, 60)[0])
        pe = stream.read(26)
    if (len(pe) != 26 or pe[:4] != b"PE\0\0" or struct.unpack_from("<H", pe, 4)[0] != 0x8664
            or struct.unpack_from("<H", pe, 24)[0] != 0x20B
            or struct.unpack_from("<H", pe, 22)[0] & 0x2002 != 0x0002):
        raise ValueError("Expected a 64-bit Windows x64 executable")


def package_windows(binary, archive, work):
    verify_pe(binary)
    files = {"DataStudio.exe": binary, **LICENSE_FILES, **THEME_FILES}
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as package:
        for name, source in files.items():
            package.write(source, "DataStudio/" + name)
    with zipfile.ZipFile(archive) as package:
        if package.testzip() or set(package.namelist()) != {"DataStudio/" + name for name in files}:
            raise ValueError("Invalid portable Windows archive")
        package.extractall(work)
    for name, source in files.items():
        if sha256(work / "DataStudio" / name) != sha256(source):
            raise ValueError("Archived file differs from the source: " + name)
    return sha256(binary)


def package_deb(binary, archive, work, version, *, release=False):
    package_id = "datastudio" if release else "datastudio-candidate"
    display_name = "DataStudio" if release else "DataStudio (QA Candidate)"
    with binary.open("rb") as stream:
        header = stream.read(20)
    if len(header) != 20 or header[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H", header, 18)[0] != 62:
        raise ValueError("Expected an amd64 Linux executable")
    tree = work / "debian" / package_id
    executable = tree / "usr/bin" / package_id
    executable.parent.mkdir(parents=True)
    shutil.copyfile(binary, executable)
    executable.chmod(0o755)
    subprocess.run(["strip", "--strip-unneeded", executable], check=True)
    docs = tree / "usr/share/doc" / package_id
    docs.mkdir(parents=True)
    for name, source in LICENSE_FILES.items():
        shutil.copyfile(source, docs / name)
    for name, source in THEME_FILES.items():
        destination = tree / "usr/share/datastudio" / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
    # Debian slim installations retain copyright even when other docs are excluded.
    with (docs / "copyright").open("wb") as copyright_file:
        for name, source in LICENSE_FILES.items():
            copyright_file.write(name.encode("ascii") + b"\n\n" + source.read_bytes() + b"\n\n")
    desktop = tree / "usr/share/applications" / (package_id + ".desktop")
    desktop.parent.mkdir(parents=True)
    desktop.write_text(f"[Desktop Entry]\nType=Application\nName={display_name}\n"
                       f"Exec=/usr/bin/{package_id}\nIcon={package_id}\n"
                       "Categories=Development;Database;\nTerminal=false\n")
    icon = tree / "usr/share/icons/hicolor/scalable/apps" / (package_id + ".svg")
    icon.parent.mkdir(parents=True)
    shutil.copyfile(ROOT / "packaging/macos/DataStudio.svg", icon)
    control = (f"Package: {package_id}\nVersion: {version}\nArchitecture: amd64\n"
               "Maintainer: DataStudio contributors <noreply@github.com>\n"
               f"Description: {display_name} desktop database workbench\n")
    (work / "debian/control").write_text(f"Source: {package_id}\n\n" + control)
    (tree / "DEBIAN").mkdir()
    generated = output("dpkg-shlibdeps", "-O", "-e" + str(executable.relative_to(work)), cwd=work)
    deps = generated.removeprefix("shlibs:Depends=")
    if deps == generated or not deps:
        raise ValueError("Could not identify the linked runtime libraries")
    # GPUI's Vulkan loader can be opened at runtime, independently of ELF NEEDED entries.
    if "libvulkan1" not in deps.split(", "):
        deps += ", libvulkan1"
    (tree / "DEBIAN/control").write_text(control + "Depends: " + deps + "\n")
    # The installed /usr directories must also be traversable by ordinary users
    # when the build process has a private umask.
    for entry in [tree, *tree.rglob("*")]:
        entry.chmod(0o755 if entry.is_dir() or entry == executable else 0o644)
    subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", tree, archive], check=True)
    if output("dpkg-deb", "-f", archive, "Architecture") != "amd64" or output("dpkg-deb", "-f", archive, "Depends") != deps:
        raise ValueError("Packaged Debian architecture or runtime dependencies changed")
    extracted = work / "unpacked"
    subprocess.run(["dpkg-deb", "-x", archive, extracted], check=True)
    for source in tree.glob("usr/**/*"):
        if source.is_file() and sha256(source) != sha256(extracted / source.relative_to(tree)):
            raise ValueError("Incorrect file in the Debian package")
    return sha256(executable)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=TARGETS)
    parser.add_argument("input", type=Path, help="native release executable or DataStudio.app")
    parser.add_argument("destination", type=Path, help="new output directory")
    args = parser.parse_args()
    binary = args.input.absolute()
    destination = args.destination.absolute()
    revision = output("git", "rev-parse", "HEAD")
    clean = not output("git", "status", "--porcelain=v1", "--untracked-files=normal")
    metadata = json.loads(output("cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version=1"))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "datastudio")
    suffix = ".deb" if args.platform == "ubuntu-amd64" else ".zip"
    name = f"DataStudio-{version}-candidate-{args.platform}-{revision[:12]}{suffix}"
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists():
        raise ValueError("Choose a new destination directory to keep existing packages")
    with tempfile.TemporaryDirectory(prefix="datastudio-candidate-", dir=destination.parent) as temp:
        work = Path(temp)
        result = work / "result"
        result.mkdir()
        archive = result / name
        if args.platform.startswith("macos-"):
            binary_hash = package_mac(binary, archive, work, args.platform.split("-")[1], version)
        elif args.platform == "windows-x64":
            binary_hash = package_windows(binary, archive, work)
        else:
            timestamp = output("git", "show", "-s", "--format=%ct", "HEAD")
            binary_hash = package_deb(binary, archive, work, f"{version.replace('-', '~', 1)}~qa{timestamp}.{revision[:12]}")
        digest = sha256(archive)
        evidence = {"status": "QA candidate", "platform": args.platform, "version": version,
                    "source_head": revision, "clean_checkout": clean,
                    "archive": name, "bytes": archive.stat().st_size,
                    "archive_sha256": digest, "executable_sha256": binary_hash,
                    "cargo_lock_sha256": sha256(ROOT / "Cargo.lock")}
        (result / "candidate.json").write_text(json.dumps(evidence, indent=2) + "\n")
        (result / "SHA256SUMS").write_text(f"{digest}  {name}\n")
        result.rename(destination)
    print(destination / name)


if __name__ == "__main__":
    main()
