#!/usr/bin/env python3
"""Paired, serial release benchmarks. Timings are evidence, never CI thresholds."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
FIX = ROOT / "crates/pristine/tests/fixtures"
LUNE = ROOT / "tools/.bin/lune"
RUNNER = ROOT / "tools/linked-runner.luau"


def run(*cmd, cache="off", success=True):
    env = dict(os.environ, PRISTINE_PROOF_CACHE=str(cache), PRISTINE_Z3_TIMEOUT_MS="3000",
               PRISTINE_API_DUMP_OFFLINE="1", PRISTINE_LUNE=str(LUNE))
    start = time.perf_counter_ns()
    proc = subprocess.run(cmd, capture_output=True, env=env, timeout=60, text=True)
    ms = (time.perf_counter_ns() - start) / 1e6
    if (proc.returncode == 0) != success:
        raise RuntimeError(f"{cmd}: {proc.stdout} {proc.stderr}")
    return ms, proc.stdout if success else proc.stderr


def prepare(binary, work):
    src = FIX / "transactions"
    shutil.copytree(src / "linked", work, ignore=shutil.ignore_patterns(".pristine"))
    with (work / "server/src/lib.pr").open("a") as out:
        out.write("\n" + (src / "purchase.pr").read_text())
    place = work / "shop.rbxlx"
    run(binary, "build", work / "server", "--client", work / "client",
        "--rojo", work / "shop.project.json", "-o", place, "--release")
    return place


def transaction(place, prior, depth):
    _, output = run(LUNE, "run", RUNNER, place, "2", Path(__file__).with_name("purchases.luau").resolve(),
                    str(prior), str(depth))
    transcript = json.loads(output)
    result = transcript["result"]
    if (transcript.get("completed") is not True or result["accepted"] != 64
            or result["prior"] != prior or result["depth"] != depth or result["microseconds"] <= 0):
        raise RuntimeError(output)
    return result["microseconds"]


def verify(binary, source, cache, expected):
    ms, raw = run(binary, "verify", source, "--json", cache=cache, success=expected == "proved")
    if [r["status"] for r in json.loads(raw)] != [expected]:
        raise RuntimeError(raw)
    return ms


def measure(binary, place, case, i):
    if case.startswith("purchase/"):
        return transaction(place, *map(int, case.split("/")[1:]))
    if case == "steering":
        path = ROOT / "examples/dive-steering"
        return run(binary, "build", path / "server", "--client", path / "client",
                   "--rojo", path / "dive.project.json", "-o", place.parent / "steering.rbxlx",
                   "--release")[0]
    name, mode = case.split("/")
    cache = {"off": "off", "cold": place.parent / f"{name}-{i}", "warm": place.parent / name}[mode]
    source = {"debit": "contracts/debit", "control": "contracts/aggregate/control",
              "mutant": "contracts/aggregate/mutant", "transition": "transactions/purchase"}[name]
    return verify(binary, FIX / (source + ".pr"), cache, "refuted" if name == "mutant" else "proved")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compilers", nargs="+", type=Path)
    parser.add_argument("--samples", type=int, default=31)
    parser.add_argument("--full", action="store_true", help="include solver and stress workloads")
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("samples must be positive")
    cases = ["purchase/0/1", "purchase/100/1", "purchase/1/100", "steering"]
    if args.full:
        cases += ["purchase/500/1", "purchase/2000/1", "control/off", "mutant/off"]
        cases += [f"{name}/{mode}" for name in ("debit", "transition") for mode in ("off", "cold", "warm")]
    with tempfile.TemporaryDirectory() as tmp:
        jobs = []
        for n, compiler in enumerate(args.compilers):
            binary = compiler.resolve()
            place = prepare(binary, Path(tmp) / str(n))
            scripts = ET.parse(place).findall('.//*[@name="Source"]')
            info = {"version": run(binary, "--version")[1].strip(),
                    "sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                    "script_bytes": [len(s.text.encode()) for s in scripts],
                    "samples": {case: [] for case in cases}}
            jobs.append((binary, place, info))
        for case in cases:
            for i in range(-1, args.samples):
                for binary, place, info in (jobs if i % 2 == 0 else reversed(jobs)):
                    value = measure(binary, place, case, i)
                    if i >= 0:
                        info["samples"][case].append(value)
        for _, _, info in jobs:
            info["summary"] = {
                name: {"median": statistics.median(values), "p95": sorted(values)[math.ceil(.95 * len(values)) - 1],
                       "unit": "us/purchase" if name.startswith("purchase/") else "ms"}
                for name, values in info["samples"].items()
            }
        print(json.dumps({"lune": run(LUNE, "--version")[1].strip(),
                          "rojo": run("rojo", "--version")[1].strip(), "z3": run("z3", "-version")[1].strip(),
                          "results": [info for _, _, info in jobs]}, indent=2))


if __name__ == "__main__":
    main()
