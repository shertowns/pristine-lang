"""Package, verify and collect native Pristine release archives."""
import argparse
import gzip
import hashlib
import io
from pathlib import Path
import re
import stat
import struct
import subprocess
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    "x86_64-unknown-linux-gnu": ("elf", 62),
    "aarch64-unknown-linux-gnu": ("elf", 183),
    "x86_64-apple-darwin": ("mach", 0x01000007),
    "aarch64-apple-darwin": ("mach", 0x0100000C),
    "x86_64-pc-windows-msvc": ("pe", 0x8664),
    "aarch64-pc-windows-msvc": ("pe", 0xAA64),
}


def version(root=ROOT):
    manifest = root / "crates/pristine/Cargo.toml"
    return re.search(r'^version = "([^"]+)"$', manifest.read_text(), re.M)[1]


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def filename(release, target):
    if target not in TARGETS or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?", release):
        raise ValueError("invalid version or target")
    ext = "zip" if TARGETS[target][0] == "pe" else "tar.gz"
    return f"pristine-{release}-{target}.{ext}"


def executable_name(target):
    return "pristine.exe" if TARGETS[target][0] == "pe" else "pristine"


def check_binary(data, target):
    """Match the actual 64-bit executable header against its advertised target."""
    kind, machine = TARGETS[target]
    valid = False
    if len(data) >= 64:
        if kind == "elf" and data.startswith(b"\x7fELF\x02\x01"):
            file_type, cpu = struct.unpack_from("<HH", data, 16)
            valid = file_type in (2, 3) and cpu == machine
        elif kind == "mach" and data.startswith(b"\xcf\xfa\xed\xfe"):
            cpu, _, file_type = struct.unpack_from("<III", data, 4)
            valid = cpu == machine and file_type == 2
        elif kind == "pe" and data.startswith(b"MZ"):
            offset = struct.unpack_from("<I", data, 60)[0]
            if 64 <= offset <= len(data) - 26 and data[offset:offset+4] == b"PE\0\0":
                cpu = struct.unpack_from("<H", data, offset + 4)[0]
                magic = struct.unpack_from("<H", data, offset + 24)[0]
                valid = cpu == machine and magic == 0x20B
    if not valid:
        raise ValueError(f"executable does not match {target}")
    # Check both UTF-8 and wide strings including the Windows debug directory.
    for raw in (data, data.replace(b"\0", b"")):
        lower = raw.lower().replace(b"\\", b"/")
        if any(s in lower for s in (b"/users/", b"/home/", b"/private/var/", b"/var/folders/",
                                    b"/.cargo/registry/", b"/.rustup/toolchains/", b"/runner/_work/",
                                    b":/a/", b":/hostedtoolcache/", b"/__w/")):
            raise ValueError("executable contains an absolute build path")


def package(binary, target, directory, *, release=None):
    expected = release or version()
    path = directory / filename(expected, target)
    data = binary.read_bytes()
    check_binary(data, target)
    actual = subprocess.check_output([binary.resolve(), "--version"], text=True, timeout=15).strip()
    if actual != "pristine " + expected:
        raise ValueError(f"expected pristine {expected}, found {actual}")
    directory.mkdir()
    name = executable_name(target)
    if path.suffix == ".zip":
        entry = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
        entry.create_system = 3
        entry.external_attr = (stat.S_IFREG | 0o755) << 16
        with zipfile.ZipFile(path, "x") as archive:
            archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)
    else:
        entry = tarfile.TarInfo(name)
        entry.mode = 0o755
        entry.size = len(data)
        with path.open("xb") as file, gzip.GzipFile(filename="", mode="wb", fileobj=file, mtime=0) as stream:
            with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                archive.addfile(entry, io.BytesIO(data))
    write_checksums(directory, [path])
    return path


def write_checksums(directory, files):
    lines = "".join(f"{sha(p)}  {p.name}\n" for p in sorted(files))
    (directory / "SHA256SUMS").write_bytes(lines.encode("ascii"))


def verified_bytes(path):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    checksums = path.with_name("SHA256SUMS").read_text().splitlines()
    entries = [line for line in checksums if line.endswith("  " + path.name)]
    if entries != [f"{digest}  {path.name}"]:
        raise ValueError(f"missing, ambiguous or incorrect checksum for {path.name}")
    if path.suffix == ".zip":
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            if len(archive.infolist()) != 1:
                raise ValueError("expected exactly one archive member")
            entry = archive.infolist()[0]
            if (entry.filename != "pristine.exe" or not entry.file_size
                    or not stat.S_ISREG(entry.external_attr >> 16)):
                raise ValueError("expected a regular file named pristine.exe")
            return digest, archive.read(entry)
    with tarfile.open(fileobj=io.BytesIO(gzip.decompress(data)), mode="r:") as archive:
        members = archive.getmembers()
        if len(members) != 1:
            raise ValueError("expected exactly one archive member")
        entry = members[0]
        if entry.name != "pristine" or not entry.isfile() or entry.mode != 0o755 or entry.size == 0:
            raise ValueError("expected an executable named pristine")
        return digest, archive.extractfile(entry).read()


def install(path, destination):
    digest, data = verified_bytes(path)
    # Never use member paths to decide where to write.
    with destination.open("xb") as out:
        out.write(data)
    destination.chmod(0o755)
    return digest


def collect(inputs, directory, release):
    """Accept one independently verified archive per target, with no extras."""
    expected = {filename(release, target): target for target in TARGETS}
    files = sorted(p for p in inputs.rglob("*") if p.is_file() and p.name != "SHA256SUMS")
    if sorted(p.name for p in files) != sorted(expected):
        raise ValueError("expected exactly one archive per release target")
    archives = {}
    for path in files:
        digest, data = verified_bytes(path)
        check_binary(data, expected[path.name])
        archive = path.read_bytes()
        if hashlib.sha256(archive).hexdigest() != digest:
            raise ValueError("archive changed during verification")
        archives[path.name] = archive
    directory.mkdir()
    for name, archive in archives.items():
        (directory / name).write_bytes(archive)
    write_checksums(directory, [directory / name for name in archives])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="native executable or directory of staged downloads")
    parser.add_argument("directory", type=Path, help="new directory for archives and SHA256SUMS")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--target", choices=TARGETS)
    mode.add_argument("--collect", metavar="VERSION", help="assemble a complete release")
    args = parser.parse_args()
    if args.collect:
        collect(args.input, args.directory, args.collect)
    else:
        print(package(args.input, args.target, args.directory))


if __name__ == "__main__":
    main()
