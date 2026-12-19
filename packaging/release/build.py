#!/usr/bin/env python3
"""Build and check native release files from this runner's tested candidate."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
from assets import candidate, cargo_version, finish_platform

ROOT = candidate.ROOT


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def check_file(path, expected):
    if candidate.sha256(path) != expected:
        raise ValueError("Packaged file differs from its verified input: " + path.name)


def build_mac(archive, output, version, platform, digest, work, qa):
    stage = work / "image"
    run("ditto", "-x", "-k", archive, stage)
    arch = platform.removeprefix("macos-")
    if candidate.verify_mac(stage / "DataStudio.app", arch, version) != digest:
        raise ValueError("Wrong Mac executable in release payload")
    (stage / "Applications").symlink_to("/Applications")
    dmg = output / f"DataStudio-{version}-{platform}.dmg"
    run("hdiutil", "create", "-srcfolder", stage, "-volname", "DataStudio", "-format", "UDZO", dmg)
    run("hdiutil", "verify", dmg)
    mount = work / "mounted"
    mount.mkdir()
    run("hdiutil", "attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", mount, dmg)
    try:
        if os.readlink(mount / "Applications") != "/Applications":
            raise ValueError("Incorrect Applications shortcut")
        check_file(mount / "LICENSE", candidate.sha256(ROOT / "LICENSE"))
        installed = work / "installed" / "DataStudio.app"
        installed.parent.mkdir()
        run("ditto", mount / "DataStudio.app", installed)
    finally:
        run("hdiutil", "detach", mount)
    if candidate.verify_mac(installed, arch, version) != digest:
        raise ValueError("Installed Mac binary differs from the signed input")
    run(sys.executable, ROOT / "tests/desktop-startup.py", qa, "--executable", installed / "Contents/MacOS/datastudio")


def build_windows(archive, output, version, digest, work, qa):
    with zipfile.ZipFile(archive) as source:
        source.extractall(work)
    payload = work / "DataStudio"
    portable = output / f"DataStudio-{version}-windows-x64-portable.zip"
    shutil.copyfile(archive, portable)
    check_file(portable, candidate.sha256(archive))
    executable = payload / "DataStudio.exe"
    candidate.verify_pe(executable)
    check_file(executable, digest)
    run(sys.executable, ROOT / "tests/desktop-startup.py", qa, "--executable", executable)
    # The 0.1.1 preview updater requires this exact filename alongside Setup.
    # Launch it on its own, without the ZIP's optional theme files.
    standalone = output / f"DataStudio-{version}-windows-x64.exe"
    shutil.copyfile(executable, standalone)
    check_file(standalone, digest)
    run(sys.executable, ROOT / "tests/desktop-startup.py", qa, "--executable", standalone)
    core = version.partition("+")[0].partition("-")[0]
    iscc = Path(os.environ["ProgramFiles(x86)"]) / "Inno Setup 6/ISCC.exe"
    run(iscc, "/DPayloadDir=" + str(payload), "/DReleaseVersion=" + version,
        "/DFileVersion=" + core + ".0", "/O" + str(output), ROOT / "packaging/windows/DataStudio.iss")
    installer = output / f"DataStudio-{version}-windows-x64-setup.exe"
    run("pwsh", "-NoProfile", "-File", ROOT / "tests/windows-setup.ps1",
        "-Installer", installer, "-ExecutableHash", digest, "-ExpectedVersion", version,
        "-ThemeCatalogHash", candidate.sha256(payload / "themes/bearded/catalog.json"))


def build_linux(output, version, digest, work, qa):
    deb = output / f"DataStudio-{version}-ubuntu-amd64.deb"
    # Debian uses ~ to order prereleases before the stable version.
    base, plus, metadata = version.partition("+")
    deb_version = base.replace("-", "~", 1) + plus + metadata
    executable = ROOT / "target/release/datastudio"
    if candidate.package_deb(executable, deb, work, deb_version, release=True) != digest:
        raise ValueError("Release DEB and tested candidate contain different executables")
    if candidate.output("dpkg-deb", "-f", deb, "Version") != deb_version:
        raise ValueError("Invalid Debian release version")
    run("sudo", "apt-get", "install", "-y", deb)
    try:
        check_file(Path("/usr/bin/datastudio"), digest)
        run("dbus-run-session", "--", "xvfb-run", "-a", "-s", "-screen 0 1280x800x24",
            sys.executable, ROOT / "tests/desktop-startup.py", qa, "--executable", "/usr/bin/datastudio")
    finally:
        run("sudo", "apt-get", "remove", "-y", "datastudio")
    image = output / f"DataStudio-{version}-linux-x86_64.AppImage"
    tools = {
        "appimagetool": ("https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage",
                         "e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03"),
        "runtime-x86_64": ("https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64",
                           "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46"),
    }
    for name, (url, expected) in tools.items():
        path = work / name
        run("curl", "--fail", "--location", "--retry", "3", "--output", path, url)
        check_file(path, expected)
    (work / "appimagetool").chmod(0o755)
    run("sh", ROOT / "packaging/linux/build-appimage.sh", deb, work / "appimagetool", work / "runtime-x86_64", image)
    run(image, "--appimage-extract", cwd=work, stdout=subprocess.DEVNULL)
    check_file(work / "squashfs-root/usr/bin/datastudio", digest)
    run("bash", ROOT / "tests/appimage-startup.sh", image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=candidate.TARGETS)
    parser.add_argument("qa", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    qa = args.qa.resolve()
    output = args.output.resolve()
    version = cargo_version()
    meta = json.loads((qa / "candidate.json").read_text())
    if (meta["version"] != version or meta["platform"] != args.platform or not meta["clean_checkout"]
            or meta["source_head"] != candidate.output("git", "rev-parse", "HEAD")
            or meta["cargo_lock_sha256"] != candidate.sha256(ROOT / "Cargo.lock")):
        raise ValueError("The candidate must come from the clean release checkout and locked dependencies")
    archive = qa / meta["archive"]
    check_file(archive, meta["archive_sha256"])
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="datastudio-release-") as temp:
        work = Path(temp)
        digest = meta["executable_sha256"]
        if args.platform.startswith("macos-"):
            build_mac(archive, output, version, args.platform, digest, work, qa)
        elif args.platform == "windows-x64":
            build_windows(archive, output, version, digest, work, qa)
        else:
            build_linux(output, version, digest, work, qa)
    finish_platform(output, version, args.platform)


if __name__ == "__main__":
    main()
