"""Build and smoke-test a release from a tag on a native runner."""
import argparse
import io
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile

import release_archive as archive


def source_archive(revision, repository=archive.ROOT):
    # Older tags predate .gitattributes. Git archive otherwise applies the
    # runner's CRLF conversion to embedded Luau and bundled package sources.
    return subprocess.check_output(
        ["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf",
         "archive", "--format=tar", revision], cwd=repository)


def build_env(source, output):
    env = os.environ.copy()
    for key in ("PRISTINE_API_DUMP", "PRISTINE_FETCH_API_DUMP", "RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS"):
        env.pop(key, None)
    # Rust includes paths to panic sites even when debug symbols are stripped.
    home = Path.home()
    roots = {
        home: "/build",
        Path(env.get("CARGO_HOME", home / ".cargo")): "/deps",
        Path(env.get("RUSTUP_HOME", home / ".rustup")): "/toolchains",
        Path.cwd(): "/workspace",
        Path(tempfile.gettempdir()): "/tmp",
        output: "/out",
        source: "/src",
    }
    # rustc applies the last matching prefix. Include canonical path spellings.
    flags = []
    for path, replacement in sorted(roots.items(), key=lambda p: len(str(p[0]))):
        for prefix in sorted({str(path), str(path.resolve()), path.as_posix()}):
            flags.append(f"--remap-path-prefix={prefix}={replacement}")
    if os.name == "nt":
        flags.append("-Ctarget-feature=+crt-static")
    env.update(CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags), CARGO_INCREMENTAL="0",
               CARGO_PROFILE_RELEASE_STRIP="symbols", CARGO_PROFILE_RELEASE_DEBUG="0",
               PRISTINE_API_DUMP_OFFLINE="1", TZ="UTC")
    return env


def smoke(binary, release):
    with tempfile.TemporaryDirectory(prefix="pristine installed ") as tmp:
        work = Path(tmp)
        def run(*args):
            return subprocess.check_output([binary.resolve(), *args], cwd=work,
                                           encoding="utf-8", timeout=60).strip()

        if run("--version") != f"pristine {release}":
            raise ValueError("unexpected installed version")
        (work / "debit.pr").write_text(
            'pub fn debit(a: int, b: int) -> int { if a >= b { a - b } else { -1 } }\n'
            'test "balance" { assert debit(9, 3) == 6 }\n', encoding="utf-8")
        run("check", "debit.pr")
        run("test", "debit.pr", "--root-only", "--fail-empty")
        if run("run", "debit.pr", "debit", "9", "3") != "6":
            raise ValueError("unexpected reference result")
        run("emit", "debit.pr", "--release", "-o", "debit.luau")
        if "--!strict" not in (work / "debit.luau").read_text(encoding="utf-8"):
            raise ValueError("missing strict Luau output")
        run("std", "arrays")


def build(source, target, directory):
    release = archive.version(source)
    with tempfile.TemporaryDirectory(prefix="pristine-build-") as tmp:
        output = Path(tmp)
        env = build_env(source, output)
        subprocess.run(["cargo", "build", "--release", "--locked", "--target", target,
                        "--target-dir", output, "-p", "pristine"], cwd=source, env=env, check=True)
        name = archive.executable_name(target)
        binary = output / target / "release" / name
        if archive.TARGETS[target][0] == "mach":
            subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none",
                            "--identifier", "pristine", binary], check=True)
            subprocess.run(["codesign", "--verify", "--strict", binary], check=True)
        path = archive.package(binary, target, directory, release=release)
        installed = output / name
        archive.install(path, installed)
        if archive.sha(binary) != archive.sha(installed):
            raise ValueError("archive round trip changed the binary")
        smoke(installed, release)
        print(f"Verified {path.name}  {archive.sha(path)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=archive.TARGETS)
    parser.add_argument("--tag", help="exact source release tag, defaults to current checkout")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not args.tag:
        build(archive.ROOT, args.target, args.output)
        return
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.tag):
        parser.error("expected a release tag such as 0.6.0")
    ref = f"refs/tags/{args.tag}^{{commit}}"
    commit = subprocess.check_output(["git", "rev-parse", "--verify", ref],
                                     cwd=archive.ROOT, text=True).strip()
    print(f"Building {commit} ({args.tag}) for {args.target}", flush=True)
    data = source_archive(commit)
    with tempfile.TemporaryDirectory(prefix="pristine-source-") as tmp:
        source = Path(tmp)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as tree:
            tree.extractall(source, filter="data")
        if archive.version(source) != args.tag:
            parser.error("release tag and package version disagree")
        build(source, args.target, args.output)


if __name__ == "__main__":
    main()
