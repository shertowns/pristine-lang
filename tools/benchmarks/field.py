"""Check the frozen transition corpus and archive the complete v1 evidence."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = Path("crates/pristine/tests/fixtures/field")
OLD = "0.4.0"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(condition, message):
    if not condition:
        raise SystemExit(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--baseline", action="store_true", help="expect the 0.4.0 verdicts")
    args = parser.parse_args()
    cli = args.compiler.resolve()
    out = args.evidence.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, PRISTINE_PROOF_CACHE="off", PRISTINE_API_DUMP_OFFLINE="1",
               PRISTINE_LUNE=str(ROOT / "tools/.bin/lune"))
    os.chdir(ROOT)
    tools = {"pristine": cli, "lune": Path(env["PRISTINE_LUNE"])}
    for name in ("z3", "rojo", "luau-analyze"):
        tools[name] = Path(shutil.which(name) or ROOT / "tools/.bin" / name)
    manifest = {k: {"sha256": sha(p)} for k, p in tools.items()}
    for name in ("pristine", "lune", "z3", "rojo"):
        manifest[name]["version"] = subprocess.check_output(
            [tools[name], "--version"], env=env, text=True, timeout=15).strip()
    if args.baseline:
        check(manifest["pristine"]["version"] == "pristine " + OLD, "wrong baseline")
    (out / "tools.json").write_text(json.dumps(manifest, indent=2) + "\n")

    def run(command, path, kind, expected, *flags):
        argv = [command, str(path), *flags, "--json=v1"]
        proc = subprocess.run([cli, *argv], env=env, capture_output=True, timeout=30, text=True)
        dest = out / (path.stem + "-" + kind + ".json")
        dest.write_text(proc.stdout)
        check(proc.returncode >= 0 and proc.stdout, (argv, proc.returncode, proc.stderr))
        report = json.loads(proc.stdout)
        check(report["schema_version"] == 1 and report["command"] == command and
              (proc.returncode == 0) == (expected == "ok") and report["outcome"] == expected,
              (argv, proc.returncode, proc.stderr, report))
        return report

    cases = json.loads((FIXTURES / "cases.json").read_text())
    check({f.stem for f in FIXTURES.glob("*.pr")} == cases.keys(), "unexpected case set")
    summary = {}
    for case, spec in cases.items():
        path = FIXTURES / (case + ".pr")
        check(sha(path) == spec["sha256"], f"{path} changed")
        bug = spec["runtime"] == "failed"
        for backend, flags in [("reference", []), ("lune", ["--release"])]:
            data = run("test", path, backend, "failed" if bug else "ok",
                       "--root-only", "--fail-empty", *flags)
            res = data["result"]
            check(res["backend"] == backend and res["completed"] == res["selected"] == 1
                  and res["failed"] == int(bug) and res["passed"] == int(not bug)
                  and res["tests"][0]["name"] == spec["test"]
                  and res["tests"][0]["status"] == spec["runtime"]
                  and (not bug or data["diagnostics"][0]["code"] == "R0002"), (case, data))
        verdict = spec["baseline" if args.baseline else "candidate"]
        outcome = ("failed" if "refuted" in verdict.values() else
                   "inconclusive" if "unknown" in verdict.values() else "ok")
        rows = run("verify", path, "verify", outcome)["result"]["proofs"]
        check(len(rows) == len(verdict) and
              {r["function"]: r["status"] for r in rows} == verdict, (case, rows, verdict))
        for row in rows:
            if row["status"] == "refuted":
                check(row["model"] and row["reason"]["kind"] == "counterexample", (case, row))
            if row["status"] == "unknown":
                check(row["reason"]["kind"] == "unsupported", row)
        summary[case] = verdict
    (out / "results.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"Checked {len(summary)} cases on both backends and {sum(map(len, summary.values()))} proofs")


if __name__ == "__main__":
    main()
