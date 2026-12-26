"""Measure matched builds and apply the publication decision to two fresh sessions."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import shutil
import statistics
import tempfile
import xml.etree.ElementTree as ET

from measure import FIX, LUNE, RUNNER, measure, prepare, run

SUITE = Path(__file__).with_name("publication").resolve()
CONTROLS = ["purchase/0/1", "purchase/100/1", "purchase/1/100", "steering"]


def check(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build(binary, dir):
    dir.mkdir()
    scripts = {}
    for case in ("profile", "flat", "fast", "change", "arrays", "split_profile"):
        src = SUITE / (case + ".pr")
        if case == "change":
            body = (SUITE / "profile.pr").read_text() + "\n" + src.read_text()
            src = dir / "change.pr"
            src.write_text(body)
        code = run(binary, "emit", src, "--release")[1]
        (dir / (case + ".luau")).write_text(code)
        scripts[case] = len(code.encode())
    for name in ("server", "client", "protocol"):
        package = dir / name
        (package / "src").mkdir(parents=True)
        fixture = FIX / "delivery" / name
        shutil.copyfile(fixture / "pristine.toml", package / "pristine.toml")
        if name == "server":
            src = 'use protocol::{Request, Reply};\n' + (SUITE / "profile.pr").read_text()
            (package / "src/lib.pr").write_text(src + "\n" + (SUITE / "server.pr").read_text())
        else:
            shutil.copyfile(fixture / "src/lib.pr", package / "src/lib.pr")
    place = dir / "reply.rbxlx"
    run(binary, "build", dir / "server", "--client", dir / "client", "--rojo",
        FIX / "delivery/delivery.project.json", "-o", place, "--release", "--optimize", "2")
    shop = prepare(binary, dir / "shop")
    for name, path in (("linked", place), ("purchase", shop)):
        scripts[name] = [len(n.text.encode()) for n in ET.parse(path).findall('.//*[@name="Source"]')]
    return {"binary": binary, "dir": dir, "linked": place, "shop": shop, "info": {
        "compiler": sha(binary), "version": run(binary, "--version")[1].strip(), "script_bytes": scripts}}


def linked(place, n=100, calls=256):
    text = run(LUNE, "run", RUNNER, place, "2", SUITE / "linked.luau", str(n), str(calls))[1]
    row = json.loads(text)
    result = row.get("result", {})
    check(row["level"] == 2 and row["completed"] is True and row["shutdown"] is True
          and row["requests"] == row["responses"] == result["requests"] == calls + 16
          and row["omitted"] == 2 * (calls + 16) and result["size"] == n
          and result["microseconds"] > 0, text)
    return result["microseconds"]


def session(jobs, samples, reversed_order):
    order = [1, 0] if reversed_order else [0, 1]
    text = run(LUNE, "run", SUITE / "paired.luau", *(jobs[j]["dir"] for j in order), str(samples))[1]
    results = json.loads(text)
    if reversed_order:
        for pair in results.values():
            pair.reverse()
    for case in ["linked/100", *CONTROLS]:
        pair = [{"samples": []}, {"samples": []}]
        for i in range(-1, samples):
            for j in (order if i % 2 == 0 else order[::-1]):
                job = jobs[j]
                value = linked(job["linked"]) if case == "linked/100" else measure(
                    job["binary"], job["shop"], case, i)
                if i >= 0:
                    pair[j]["samples"].append(value)
        results[case] = pair
    for case, pair in results.items():
        check(len(pair) == 2, case)
        for row in pair:
            values = row["samples"]
            check(len(values) == samples and all(math.isfinite(x) and x > 0 for x in values), case)
            row["unit"] = "ms/build" if case == "steering" else "us/request" if (
                case.startswith(("purchase/", "linked/"))) else "us/update"
            row["median"] = statistics.median(values)
            row["p95"] = sorted(values)[math.ceil(.95 * samples) - 1]
    return results


def decide(sessions, samples):
    reasons, ratios = [], {}
    if samples < 101:
        reasons.append("smoke run only")
    for case in sessions[0]:
        medians, tails = [], []
        for run_data in sessions:
            before, after = run_data[case]
            medians.append(after["median"] / before["median"])
            tails.append(after["p95"] / before["p95"])
            if case in ("profile/100", "profile/2000"):
                n = int(case.split("/")[1])
                check(before["unchanged_entries"] == n and before["edges"] == 3*n+2, (case, before))
                if after["unchanged_entries"] != 0 or after["edges"] >= 20:
                    reasons.append(f"{case} visited unchanged entries or >=20 edges")
            if case == "arrays/100":
                check(before["unchanged_entries"] == after["unchanged_entries"] == 100, case)
        ratios[case] = {"median": medians, "p95": tails}
        if case in ("profile/2000", "linked/100"):
            bound = .2 if case == "profile/2000" else .9
            if max(medians) > bound:
                reasons.append(f"{case} missed the median target")
        if min(tails) > 1.05:
            reasons.append(f"{case} p95 regressed >5% in both sessions")
    return {"admit": not reasons, "reasons": sorted(set(reasons)), "candidate_over_control": ratios}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--samples", type=int, default=101)
    args = parser.parse_args()
    check(args.samples > 0, "positive sample count required")
    args.output.mkdir(parents=True, exist_ok=True)
    tools = {name: {"sha256": sha(tool), "version": run(tool, flag)[1].strip()}
             for name, tool, flag in [("lune", LUNE, "--version"),
                 ("rojo", Path(shutil.which("rojo")), "--version"),
                 ("z3", Path(shutil.which("z3")), "-version")]}
    with tempfile.TemporaryDirectory() as tmp:
        jobs = [build(binary.resolve(), Path(tmp) / str(i))
                for i, binary in enumerate((args.baseline, args.candidate))]
        meta = {"compilers": [job["info"] for job in jobs], "tools": tools,
                "samples": args.samples, "order": ["baseline-first", "candidate-first"]}
        (args.output / "inputs.json").write_text(json.dumps(meta, indent=2) + "\n")
        runs = []
        for i in range(2):
            data = session(jobs, args.samples, bool(i))
            runs.append(data)
            (args.output / f"session-{i+1}.json").write_text(json.dumps(data, indent=2) + "\n")
            print(f"Session {i+1} completed", flush=True)
        decision = decide(runs, args.samples)
        (args.output / "decision.json").write_text(json.dumps(decision, indent=2) + "\n")
        print(json.dumps({k: decision[k] for k in ("admit", "reasons")}, indent=2))


if __name__ == "__main__":
    main()
