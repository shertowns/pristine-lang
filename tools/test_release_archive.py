"""Exercise the local release package without requiring a compiled CLI."""
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import release_archive as release


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="pristine release ")
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.exe = self.root / "pristine"
        self.exe.write_bytes(b"test executable")
        version = patch.object(release.subprocess, "check_output", return_value=f"pristine {release.version()}\n")
        self.reported = version.start()
        self.addCleanup(version.stop)

    def package(self, directory="dist"):
        return release.package(self.exe, "x86_64-unknown-linux-gnu", self.root / directory)

    def test_round_trip_is_reproducible_and_never_replaces_files(self):
        archive = self.package()
        self.exe.chmod(0o700)
        self.assertEqual(self.package("second").read_bytes(), archive.read_bytes())
        installed = self.root / "installed"
        self.assertEqual(release.install(archive, installed), release.sha(archive))
        self.assertEqual(installed.read_bytes(), self.exe.read_bytes())
        self.assertEqual(installed.stat().st_mode & 0o777, 0o755)
        with self.assertRaises(FileExistsError):
            self.package()
        with self.assertRaises(FileExistsError):
            release.install(archive, self.exe)
        self.assertEqual(self.exe.read_bytes(), b"test executable")

    def test_wrong_version_or_checksum_fails_before_installation(self):
        self.reported.return_value = "pristine old"
        with self.assertRaises(ValueError):
            self.package()
        self.assertFalse((self.root / "dist").exists())
        self.reported.return_value = "pristine " + release.version()
        archive = self.package()
        checksum = archive.with_name("SHA256SUMS")
        line = checksum.read_text()
        for manifest in ("", line + line, line.replace(archive.name, "other.tar.gz"), "0" * 64 + line[64:]):
            checksum.write_text(manifest)
            with self.subTest(manifest=manifest), self.assertRaises(ValueError):
                release.install(archive, self.root / "installed")
            self.assertFalse((self.root / "installed").exists())

    def test_exact_member_and_mode_are_required_even_with_a_matching_checksum(self):
        archive = self.root / "fixture.tar.gz"
        for names, mode in [([], 0o755), (["other"], 0o755), (["pristine"], 0o644),
                            (["pristine", "extra"], 0o755)]:
            with tarfile.open(archive, "w:gz") as output:
                for name in names:
                    entry = tarfile.TarInfo(name)
                    entry.mode, entry.size = mode, 1
                    output.addfile(entry, io.BytesIO(b"x"))
            archive.with_name("SHA256SUMS").write_text(f"{release.sha(archive)}  {archive.name}\n")
            with self.subTest(names=names, mode=mode), self.assertRaises(ValueError):
                release.install(archive, self.root / "installed")
            self.assertFalse((self.root / "installed").exists())


if __name__ == "__main__":
    unittest.main()
