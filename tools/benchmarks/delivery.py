"""Rebuild the frozen two-client cases and check each fault at its intended step."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "crates/pristine/tests/fixtures/delivery"
SCHEDULE = FIXTURE / "schedules.json"
RECOVERY = FIXTURE / "recovery.json"
DRIVER = ROOT / "tools/linked.py"
RUNNER = ROOT / "tools/linked-runner.luau"
SCENARIO = FIXTURE / "scripted.luau"

# Mutate one component at a time. Two failures are transport faults injected
# in a private copy of the runner. The rest are changes to Pristine modules.
FAULTS = {
    "accept_old": ("client", "seq > current.seq", "seq != current.seq"),
    "keep_first": ("server", 'if draft.mode == "burst" {\n        draft.waiting = Some(order)',
                   'if draft.mode == "burst" {\n        if draft.waiting == None { draft.waiting = Some(order) }'),
    "reuse_session": ("runner", "local recipient = pair.outbound[player]",
                      "local recipient = pair.outbound[ctx.players[playerIndex[player]]]"),
    "ack_local": ("server", "draft.confirmed = false", "draft.confirmed = true"),
    "double_credit": ("server", "if let recorded = draft.orders[key] { return recorded }", ""),
    "last_caller": ("server", "let target = player",
                    "let target = if repeated { previous[] ?? player } else { player }"),
    "leak": ("runner", "function connection:Disconnect()",
             "function connection:Disconnect() if self.callback then return end"),
    "ignore_epoch": ("server", " && epoch == job.epoch", ""),
    "ignore_worker": ("server", "worker == job.worker && ", ""),
    "overwrite_done": ("server", " && !job.done", ""),
    "forget_saved": ("server", "next.confirmed = true", "next.orders = Map.new(); next.confirmed = true"),
}


def require(condition, detail):
    if not condition:
        raise SystemExit(detail)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(argv, output, status=0):
    proc = subprocess.run(argv, capture_output=True, timeout=60)
    output.write_bytes(proc.stdout)
    require(proc.returncode == status, (argv[:7], proc.returncode, proc.stderr[:800], proc.stdout[:1000]))
    row = json.loads(proc.stdout)
    require(row["schema_version"] == 1, output)
    return row


def stage(where, fault):
    src = {p: (FIXTURE / p / "src/lib.pr").read_text() for p in ("client", "server", "protocol")}
    src["server"] += "\n" + (FIXTURE / "lease.pr").read_text()
    runner = RUNNER
    if fault:
        src["runner"] = RUNNER.read_text()
        key, old, new = FAULTS[fault]
        require(src[key].count(old) == 1, f"invalid mutation site for {fault}")
        src[key] = src[key].replace(old, new)
        if key == "runner":
            runner = where / "runner.luau"
            runner.write_text(src["runner"])
        del src["runner"]
    for package, text in src.items():
        dest = where / package
        (dest / "src").mkdir(parents=True, exist_ok=True)
        (dest / "pristine.toml").write_bytes((FIXTURE / package / "pristine.toml").read_bytes())
        (dest / "src/lib.pr").write_text(text)
    return runner


def link(cli, where, label, level, release):
    flags = ["--optimize", str(level)] + (["--release"] if release else [])
    path = where / (label + ".rbxlx")
    row = command([cli, "build", where / "server", "--client", where / "client",
                   "--rojo", FIXTURE / "delivery.project.json", "-o", path, "--json=v1", *flags],
                  where / (label + "-build.json"))
    require(row["command"] == "build" and row["outcome"] == "ok" and row["result"]["linked"], row)
    profiles = row["result"]["profiles"]
    require({p["realm"] for p in profiles} == {"client", "server"} and all(
            p["optimize"] == level and p["release"] is release for p in profiles), profiles)
    return path


def check_pure(cli, where, label, flags):
    for package, count in (("client", 1), ("server", 4)):
        row = command([cli, "test", where / package, "--root-only", "--fail-empty", "--json=v1", *flags],
                      where / (label + "-" + package + "-tests.json"))
        tests = row["result"]
        require(row["command"] == "test" and row["outcome"] == "ok" and
                tests["selected"] == tests["completed"] == tests["passed"] == count and
                tests["backend"] == ("r-engine" if flags else "reference"), row)


def exercise(place, runner, out, schedule, case, level, expected):
    status = 1 if expected else 0
    row = command([sys.executable, DRIVER, place, str(level), SCENARIO, schedule, case, "--runner", runner],
                  out.with_suffix(".json"), status)
    require(row["outcome"] == ("failed" if expected else "passed"), (out, row.get("error")))
    if expected:
        fail = row["error"]["instruction"]
        require(fail.get("label") == expected and fail["index"] == len(row["schedule"]["observations"]) + 1,
                (out, expected, row["error"]))
        if expected == "recipient":
            require(fail["event"]["player"] == 2 and "unexpected recipient" in row["error"]["message"], fail)
        elif expected == "shutdown":
            require("server listener survived shutdown" in row["error"]["message"], row["error"])
        else:
            require(fail["actual"] != fail["expected"], fail)
    replay = command(row["replay"]["argv"], out.with_suffix(".replay.json"), status)
    require(replay["replay"]["matches"] and replay["outcome"] == row["outcome"], out)
    # Error prose can contain generated line numbers. Compare decisions, inputs
    # and routing here, including the first failed instruction on each mutant.
    return {k: row.get(k) for k in ("completed", "shutdown", "requests", "responses", "events",
            "schedule", "result")} | {"failed": row.get("error", {}).get("instruction")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--quick", action="store_true", help="release at level 2 only")
    args = parser.parse_args()
    cli, out = args.compiler.resolve(), args.evidence.resolve()
    suffix = ".exe" if os.name == "nt" else ""
    os.environ.setdefault("PRISTINE_LUNE", str(ROOT / "tools/.bin" / ("lune" + suffix)))
    os.environ.setdefault("PRISTINE_R_ENGINE", str(ROOT / "tools/.bin" / ("r-engine" + suffix)))
    os.environ["PRISTINE_API_DUMP_OFFLINE"] = "1"
    require(sha(SCHEDULE) == "a2f6ca1c73f735aa1bcb1c5bda9e6234d2a0ebfa66f0c7210097b7524b8c7439",
            "schedule changed")
    require(sha(RECOVERY) == "ed0ca406155990455e0fc515e90f8790d414db60e2e6dc03a71976ce2954edb8",
            "recovery schedule changed")
    require(sha(FIXTURE / "lease.pr") == "e5787768b7144c2c0cccacc79b85995c7044a6a0ba1f623c675199003d8b6ccd",
            "lease changed")
    cases, faults = {}, {}
    for path in (SCHEDULE, RECOVERY):
        for case, spec in json.loads(path.read_text()).items():
            require(case not in cases, f"duplicate case {case}")
            cases[case] = path
            for name, label in spec["mutants"].items():
                faults.setdefault(name, []).append((case, label))
    # Keep the original schedules byte-for-byte, including the duplicate
    # after a successful completion. Mutate its guard in a private build.
    faults["overwrite_done"] = [("lease_current_first", "complete")]
    total = sum(map(len, faults.values()))
    require(faults.keys() == FAULTS.keys() and len(cases) == 9 and total == 12, "unexpected case set")
    summary = {"compiler": sha(cli), "driver": sha(DRIVER), "runner": sha(RUNNER),
               "r-engine": sha(Path(os.environ["PRISTINE_R_ENGINE"])),
               "lune": sha(Path(os.environ["PRISTINE_LUNE"])), "scenario": sha(SCENARIO),
               "schedule": sha(SCHEDULE), "recovery": sha(RECOVERY),
               "configurations": [], "controls": 0, "mutants": 0, "replays": 0}
    runners = {}
    for fault in [None, *faults]:
        where = out / (fault or "control")
        where.mkdir(parents=True, exist_ok=True)
        runners[fault] = stage(where, fault)
    check_pure(cli, out / "control", "reference", [])
    baseline = {}
    for release in (False, True):
        for level in range(3):
            if args.quick and not (release and level == 2):
                continue
            label = ("release" if release else "dev") + "-" + str(level)
            flags = ["--backend", "r-engine", "--optimize", str(level)] + (["--release"] if release else [])
            check_pure(cli, out / "control", label, flags)
            summary["configurations"].append(label)
            for fault, runner in runners.items():
                where = out / (fault or "control")
                place = link(cli, where, label, level, release)
                runs = faults[fault] if fault else [(case, None) for case in cases]
                for case, expected in runs:
                    report = exercise(place, runner, where / (label + "-" + case),
                                      cases[case], case, level, expected)
                    require(baseline.setdefault((case, fault), report) == report,
                            f"unexpected cross-profile divergence in {label} {case} {fault}")
                    summary["mutants" if fault else "controls"] += 1
                    summary["replays"] += 1
            print(f"{label} passed {len(cases)} schedules, {total} fault checks "
                  f"and {len(cases) + total} fresh replays", flush=True)
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    main()
