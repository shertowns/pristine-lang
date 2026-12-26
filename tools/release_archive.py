"""Package a trusted local Pristine executable for a specified Rust target."""
import argparse
import gzip
import hashlib
import io
from pathlib import Path
import re
import subprocess
import tarfile


def version():
    manifest = Path(__file__).resolve().parents[1] / "crates/pristine/Cargo.toml"
    return re.search(r'^version = "([^"]+)"$', manifest.read_text(), re.M)[1]


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def package(binary, target, directory):
    if not re.fullmatch(r"[a-z0-9_]+(?:-[a-z0-9_]+)+", target):
        raise ValueError(f"invalid target {target!r}")
    expected = version()
    actual = subprocess.check_output([binary.resolve(), "--version"], text=True, timeout=15).strip()
    if actual != "pristine " + expected:
        raise ValueError(f"expected pristine {expected}, found {actual}")
    data = binary.read_bytes()
    directory.mkdir()
    path = directory / f"pristine-{expected}-{target}.tar.gz"
    entry = tarfile.TarInfo("pristine")
    entry.mode = 0o755
    entry.size = len(data)
    # Keep local paths, file times, users and groups out of the archive.
    with path.open("xb") as file, gzip.GzipFile(filename="", mode="wb", fileobj=file, mtime=0) as stream:
        with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            archive.addfile(entry, io.BytesIO(data))
    (directory / "SHA256SUMS").write_text(f"{sha(path)}  {path.name}\n")
    return path


def install(path, destination):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    checksums = path.with_name("SHA256SUMS").read_text().splitlines()
    entries = [line for line in checksums if line.endswith("  " + path.name)]
    if entries != [f"{digest}  {path.name}"]:
        raise ValueError(f"missing, ambiguous or incorrect checksum for {path.name}")
    # Never use member paths to decide where to write.
    with tarfile.open(fileobj=io.BytesIO(gzip.decompress(data)), mode="r:") as archive:
        members = archive.getmembers()
        if len(members) != 1:
            raise ValueError("expected exactly one archive member")
        entry = members[0]
        if entry.name != "pristine" or not entry.isfile() or entry.mode != 0o755 or entry.size == 0:
            raise ValueError("expected an executable named pristine")
        with archive.extractfile(entry) as executable, destination.open("xb") as out:
            out.write(executable.read())
    destination.chmod(0o755)
    return digest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("directory", type=Path, help="new directory for the archive and SHA256SUMS")
    parser.add_argument("--target", required=True, help="Rust target triple used to build the executable")
    args = parser.parse_args()
    print(package(args.binary, args.target, args.directory))


if __name__ == "__main__":
    main()
