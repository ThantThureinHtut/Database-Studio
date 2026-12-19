"""Regression checks for candidate contents, architecture, and installation layout."""
import importlib.util
import os
from pathlib import Path
import platform
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

sys.dont_write_bytecode = True
root = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("candidate", root / "packaging/desktop/candidate.py")
candidate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(candidate)


class PackageTests(unittest.TestCase):
    def test_portable_archive_contains_only_the_executable_notices_and_themes(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            # The packager reads the PE signature, COFF machine and optional header.
            header = bytearray(512)
            header[:2] = b"MZ"
            struct.pack_into("<I", header, 60, 128)
            header[128:132] = b"PE\0\0"
            struct.pack_into("<H", header, 132, 0x8664)
            struct.pack_into("<H", header, 150, 0x0022)
            struct.pack_into("<H", header, 152, 0x020B)
            exe = work / "datastudio.exe"
            exe.write_bytes(header)
            (work / "local-query.sql").write_text("synthetic workbench data")
            archive = work / "test.zip"
            candidate.package_windows(exe, archive, work / "verify")
            with zipfile.ZipFile(archive) as package:
                self.assertEqual(set(package.namelist()),
                                 {"DataStudio/" + name for name in ["DataStudio.exe", *candidate.LICENSE_FILES, *candidate.THEME_FILES]})
            for machine, flags in [(0xAA64, 0x0022), (0x8664, 0x2022)]:
                struct.pack_into("<H", header, 132, machine)
                struct.pack_into("<H", header, 150, flags)
                exe.write_bytes(header)
                with self.assertRaises(ValueError):
                    candidate.verify_pe(exe)

    @unittest.skipUnless(sys.platform == "linux" and platform.machine() == "x86_64", "needs amd64 Linux")
    def test_deb_installs_an_executable_with_its_runtime_dependencies(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            source = work / "fixture.c"
            source.write_text('#include <stdio.h>\nint main(void) { puts("fixture"); return 0; }\n')
            exe = work / "fixture"
            subprocess.run(["cc", source, "-o", exe], check=True)
            deb = work / "package.deb"
            previous_umask = os.umask(0o077)
            try:
                candidate.package_deb(exe, deb, work, "0.1.0~qa1")
            finally:
                os.umask(previous_umask)
            self.assertEqual((work / "unpacked/usr").stat().st_mode & 0o777, 0o755)
            self.assertEqual((work / "unpacked/usr/share/doc/datastudio-candidate/LICENSE").stat().st_mode & 0o777, 0o644)
            self.assertTrue((work / "unpacked/usr/share/datastudio/themes/bearded/catalog.json").is_file())
            self.assertEqual(candidate.output("dpkg-deb", "-f", deb, "Package"), "datastudio-candidate")
            self.assertIn("libc6", candidate.output("dpkg-deb", "-f", deb, "Depends"))
            self.assertEqual(candidate.output(work / "unpacked/usr/bin/datastudio-candidate"), "fixture")


if __name__ == "__main__":
    unittest.main()
