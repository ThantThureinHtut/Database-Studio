#!/usr/bin/env python3
"""Start the packaged executable in a fresh workspace and observe its window."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import zipfile


def windows_visible(pid):
    from ctypes import WINFUNCTYPE, byref, windll
    from ctypes.wintypes import BOOL, DWORD, HWND, LPARAM, RECT

    user = windll.user32
    callback_type = WINFUNCTYPE(BOOL, HWND, LPARAM)
    visible = []

    @callback_type
    def visit(hwnd, _):
        owner = DWORD()
        rect = RECT()
        user.GetWindowThreadProcessId(HWND(hwnd), byref(owner))
        if owner.value == pid and user.IsWindowVisible(HWND(hwnd)) and user.GetWindowRect(HWND(hwnd), byref(rect)):
            visible.append(rect.right - rect.left > 80 and rect.bottom - rect.top > 50)
        return True

    user.EnumWindows(visit, 0)
    return any(visible)


def run(artifacts, executable=None):
    metadata = json.loads((artifacts / "candidate.json").read_text())
    archive = artifacts / metadata["archive"]
    target = metadata["platform"]
    with tempfile.TemporaryDirectory(prefix="datastudio-startup-") as temp:
        work = Path(temp)
        env = dict(os.environ, DATASTUDIO_SESSION_FILE=str(work / "fresh" / "session.json"))
        (work / "fresh").mkdir()
        if target.startswith("macos-") and sys.platform == "darwin":
            if executable:
                app = executable.parents[2]
            else:
                subprocess.run(["ditto", "-x", "-k", archive, work], check=True)
                app = work / "DataStudio.app"
            subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
            binary = app / "Contents/MacOS/datastudio"
            probe = work / "window-check"
            subprocess.run(["xcrun", "swiftc", Path(__file__).with_name("mac-candidate-window.swift"),
                            "-o", probe], check=True)
            def has_window(pid):
                return subprocess.run([probe, str(pid)]).returncode == 0
        elif target == "windows-x64" and sys.platform == "win32":
            if executable:
                binary = executable
            else:
                with zipfile.ZipFile(archive) as package:
                    package.extractall(work)
                binary = work / "DataStudio/DataStudio.exe"
            has_window = windows_visible
        elif target == "ubuntu-amd64" and sys.platform == "linux":
            # The workflow owns the fresh Xvfb display. The launcher sets the
            # workbench title after initializing its shared native window.
            binary = executable or Path("/usr/bin/datastudio-candidate")
            env.pop("WAYLAND_DISPLAY", None)
            runtime = work / "runtime"
            runtime.mkdir(mode=0o700)
            env["XDG_RUNTIME_DIR"] = str(runtime)
            def has_window(_pid):
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^DataStudio"],
                                      env=env, stdout=subprocess.DEVNULL).returncode == 0
        else:
            raise ValueError("Run the native startup check on the target operating system")
        log = work / "startup.log"
        with log.open("wb") as logfile:
            process = subprocess.Popen([binary], cwd=work, env=env, stdout=logfile, stderr=logfile)
            try:
                deadline = time.monotonic() + 45
                while time.monotonic() < deadline and process.poll() is None:
                    if has_window(process.pid):
                        time.sleep(2)
                        if process.poll() is None and has_window(process.pid):
                            print("Packaged DataStudio stayed open and displayed its native window in a fresh session.")
                            return
                    time.sleep(0.5)
                print(log.read_text(errors="replace")[-2000:], file=sys.stderr)
                raise RuntimeError(f"Packaged DataStudio did not keep a visible window (exit {process.poll()})")
            finally:
                if process.poll() is None:
                    process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifacts", type=Path)
    parser.add_argument("--executable", type=Path, help="installed or freshly extracted release executable")
    args = parser.parse_args()
    run(args.artifacts.resolve(), args.executable.resolve() if args.executable else None)
