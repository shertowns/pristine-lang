"""Exercise the local release package without requiring a compiled CLI."""
import io
import json
import struct
import subprocess
import zipfile
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import release_archive as release
import release_build


class SourceArchiveTests(unittest.TestCase):
    def test_release_rejects_an_installed_compiler_with_a_different_catalog(self):
        catalog = json.loads((release.ROOT / "crates/pristine/bindings/catalog.json").read_bytes())
        stats = {"api_sha256": catalog["api_sha256"], "build": catalog["build"],
                 "classes": len(catalog["classes"]), "enums": len(catalog["enums"])}
        for key in stats:
            with self.subTest(key=key):
                def run(*args):
                    self.assertEqual(args, ("bindings", "stats"))
                    return json.dumps({**stats, key: None})

                with tempfile.TemporaryDirectory() as work, self.assertRaisesRegex(ValueError, "tagged API"):
                    release_build.check_bindings(run, release.ROOT, Path(work))

    def test_tagged_sources_ignore_windows_checkout_conversion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args):
                return subprocess.check_output(["git", *args], cwd=root)

            git("init", "--quiet")
            source = b"-- ArrayAt\nlocal function array_at() end\n"
            (root / "array_ops.luau").write_bytes(source)
            git("-c", "core.autocrlf=false", "add", "array_ops.luau")
            tree = git("write-tree").decode().strip()
            git("config", "core.autocrlf", "true")
            git("config", "core.eol", "crlf")
            data = release_build.source_archive(tree, root)
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
                self.assertEqual(archive.extractfile("array_ops.luau").read(), source)


def executable(target):
    kind, machine = release.TARGETS[target]
    data = bytearray(256)
    if kind == "elf":
        data[:6] = b"\x7fELF\x02\x01"
        struct.pack_into("<HH", data, 16, 3, machine)
    elif kind == "mach":
        struct.pack_into("<IIII", data, 0, 0xFEEDFACF, machine, 0, 2)
    else:
        data[:2] = b"MZ"
        struct.pack_into("<I", data, 60, 128)
        data[128:132] = b"PE\0\0"
        struct.pack_into("<H", data, 132, machine)
        struct.pack_into("<H", data, 152, 0x20B)
    return bytes(data)


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="pristine release ")
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.exe = self.root / "pristine"
        self.target = "x86_64-unknown-linux-gnu"
        self.exe.write_bytes(executable(self.target))
        version = patch.object(release.subprocess, "check_output", return_value=f"pristine {release.version()}\n")
        self.reported = version.start()
        self.addCleanup(version.stop)

    def package(self, directory="dist"):
        return release.package(self.exe, self.target, self.root / directory)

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
        self.assertEqual(self.exe.read_bytes(), executable(self.target))

    def test_all_targets_round_trip_and_collect_without_host_metadata(self):
        staging = self.root / "staging"
        staging.mkdir()
        self.assertEqual(len(release.TARGETS), 6)
        for target in release.TARGETS:
            with self.subTest(target=target):
                data = executable(target)
                self.exe.write_bytes(data)
                path = release.package(self.exe, target, staging / target)
                other = release.package(self.exe, target, self.root / ("repeat-" + target))
                self.assertEqual(path.read_bytes(), other.read_bytes())
                if path.suffix == ".zip":
                    with zipfile.ZipFile(path) as z:
                        entry, = z.infolist()
                        self.assertEqual(entry.filename, "pristine.exe")
                        self.assertEqual(entry.date_time, (1980, 1, 1, 0, 0, 0))
                        self.assertEqual(entry.extra, b"")
                else:
                    with tarfile.open(path) as tar:
                        entry, = tar.getmembers()
                        self.assertEqual((entry.uid, entry.gid, entry.uname, entry.gname, entry.mtime),
                                         (0, 0, "", "", 0))
                self.assertEqual(release.verified_bytes(path)[1], data)
                for other_target in release.TARGETS.keys() - {target}:
                    with self.assertRaises(ValueError):
                        release.check_binary(data, other_target)
        dist = self.root / "release"
        release.collect(staging, dist, release.version())
        self.assertEqual(len((dist / "SHA256SUMS").read_text().splitlines()), 6)
        for path in dist.iterdir():
            if path.name != "SHA256SUMS":
                self.assertEqual(release.verified_bytes(path)[0], release.sha(path))
        next(staging.rglob("*.zip")).unlink()
        with self.assertRaisesRegex(ValueError, "exactly one"):
            release.collect(staging, self.root / "incomplete", release.version())

    def test_mismatched_target_and_build_paths_fail_before_execution(self):
        for data in (b"not an executable", executable("aarch64-unknown-linux-gnu"),
                     executable(self.target) + b"/home/builder/project",
                     executable(self.target) + "C:/Users/builder/source".encode("utf-16le")):
            self.exe.write_bytes(data)
            with self.assertRaises(ValueError):
                self.package()
        self.reported.assert_not_called()

    def test_zip_requires_one_regular_executable(self):
        path = self.root / "bad.zip"
        for name, mode in [("other.exe", 0o100755), ("pristine.exe", 0o120777),
                           ("../pristine.exe", 0o100755)]:
            info = zipfile.ZipInfo(name)
            info.external_attr = mode << 16
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr(info, b"fixture")
            release.write_checksums(path.parent, [path])
            with self.assertRaises(ValueError):
                release.install(path, self.root / "extracted.exe")
        self.assertFalse((self.root / "extracted.exe").exists())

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
