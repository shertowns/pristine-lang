"""Run a debit submission or verify the paired control and mutant fixtures."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LUNE = ROOT / "tools/.bin/lune"
RBX = HERE / "roblox-ts"
CASES = json.loads((HERE / "cases.json").read_text())
CARGO = ["cargo", "run", "--quiet", "--locked", "-p", "pristine", "--"]
MUTANT_FAILURES = [
    "exact-balance: expected 0, got -1 (number)",
    "empty-free: expected 0, got -1 (number)",
]


def compile_module(language, variant, work):
    if language == "pristine":
        source = HERE / "language" / f"{variant}.pr"
        output = subprocess.check_output(
            [*CARGO, "emit", source],
            cwd=ROOT,
        )
        (work / "debit.luau").write_bytes(output)
        return
    for name in ("package.json", "tsconfig.json"):
        shutil.copy(RBX / name, work)
    (work / "node_modules").symlink_to(RBX / "node_modules", target_is_directory=True)
    (work / "src").mkdir()
    shutil.copy(RBX / f"{variant}.ts", work / "src/debit.ts")
    subprocess.run(
        [RBX / "node_modules/.bin/rbxtsc", "--type", "package", "--noInclude", "--luau"],
        cwd=work, check=True,
    )
    shutil.copy(work / "out/debit.luau", work / "debit.luau")


def reference_failures(variant):
    source = HERE / "language" / f"{variant}.pr"
    failures = []
    for case in CASES:
        actual = subprocess.check_output(
            [*CARGO, "run", source, "debit", str(case["balance"]), str(case["price"])],
            cwd=ROOT, text=True,
        ).strip()
        if actual != str(case["expected"]):
            failures.append(f"{case['name']}: expected {case['expected']}, got {actual} (number)")
    return failures


def judge(language, variant):
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        compile_module(language, variant, work)
        for name in ("judge.luau", "cases.json"):
            shutil.copy(HERE / name, work)
        lines = subprocess.check_output([LUNE, "run", "judge.luau"], cwd=work, text=True).splitlines()
    if not lines or lines[-1] != f"checked {len(CASES)}":
        raise RuntimeError(f"incomplete judge output: {lines!r}")
    failures = lines[:-1]
    if language == "pristine" and failures != reference_failures(variant):
        raise RuntimeError(f"interpreter and Luau disagree on {variant}")
    print(f"{language}/{variant}: {len(failures)} mismatches in {len(CASES)} cases")
    for failure in failures:
        print(f"  {failure}")
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("language", choices=["pristine", "roblox-ts", "both"])
    parser.add_argument("variant", choices=["starter", "control", "mutant", "verify"])
    args = parser.parse_args()
    passed = True
    for language in (["pristine", "roblox-ts"] if args.language == "both" else [args.language]):
        if args.variant == "verify":
            control = judge(language, "control")
            mutant = judge(language, "mutant")
            passed &= not control and mutant == MUTANT_FAILURES
        else:
            passed &= not judge(language, args.variant)
    return 0 if passed else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"runner error: {error}")
