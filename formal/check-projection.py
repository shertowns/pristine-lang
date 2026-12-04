#!/usr/bin/env python3
"""Replay the same standalone source on all three engines using offline tools."""
import json
from collections import Counter
from pathlib import Path
import subprocess
import tempfile

FORMAL = Path(__file__).resolve().parent
ROOT = FORMAL.parent
FIXTURE = FORMAL / "fixtures/projection.pr"


def run(*cmd, stdin=None, cwd=ROOT):
    return subprocess.run(cmd, input=stdin, cwd=cwd, text=True, check=True,
                          stdout=subprocess.PIPE).stdout


def lean(program):
    return json.loads(run("lake", "env", "lean", "--run", "SequentialReplay.lean",
                          stdin=json.dumps(program), cwd=FORMAL))


def expect(actual, expected, label):
    if actual != expected:
        raise RuntimeError(f"{label}: expected {expected!r}, got {actual!r}")


def expect_diagnostic(exe, source, fn, code, message):
    result = subprocess.run([exe, source, fn], capture_output=True, text=True)
    matches = result.stderr.startswith(code + " ") and message in result.stderr
    if result.returncode == 0 or result.stdout or not matches:
        raise RuntimeError(f"{source.name} {fn}: expected {code} ({message}), got {result!r}")


def main():
    if "version 4.24.0," not in run("lean", "--version", cwd=FORMAL):
        raise RuntimeError("Lean 4.24.0 required")
    run("lake", "build", "Pristine.Examples", cwd=FORMAL)
    build = run("cargo", "build", "--offline", "-p", "pristine", "--example", "sequential",
                "--message-format=json")
    exe, = [row["executable"] for row in map(json.loads, build.splitlines())
            if row.get("executable") and row["target"]["name"] == "sequential"]
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        original = FIXTURE.read_text()
        mutant = tmp / "mutant.pr"
        expect(original.count("22 == 42"), 1, "mutation sites")
        mutant.write_text(original.replace("22 == 42", "22 == 43"))
        hostless = tmp / "hostless.pr"
        hostless.write_text("pub fn entry() { assert false }\nfn hidden() {}")
        context_case = ROOT / "tests/fixtures/diagnostics/resource-deinit-context"
        for source, fn, disposition, expected in [
            (hostless, "entry", "panic", []),
            (context_case / "control.pr", "entry", "panic", ["Token"]),
            (FIXTURE, "branch", "return", ["Good"]),
            (mutant, "branch", "panic", ["Last", "First"]),
            (FIXTURE, "drain", "panic", ["Last", "First"]),
            (FIXTURE, "direct_fault", "panic", ["Last", "First"]),
            (FIXTURE, "pure_return", "return", []),
            (FIXTURE, "overflow", "panic", ["First"]),
        ]:
            program = json.loads(run(exe, source, fn))
            outcome = lean(program)
            reference = json.loads(run(exe, source, fn, "reference"))
            emitted, tasks = tmp / "module.luau", tmp / "tasks.luau"
            emitted.write_text(run(exe, source, fn, "luau"))
            tasks.write_text(run(exe, source, fn, "tasks"))
            host = json.loads(run(ROOT / "tools/.bin/lune", "run",
                                  FORMAL / "fixtures/projection-driver.luau", emitted, tasks, fn))
            label = f"{source.name} {fn}"
            expect(outcome["status"], "checked", label)
            expect(outcome["disposition"], disposition, label)
            # Lune's JSON codec may encode an empty table as an object.
            expect(host["panics"] or [], reference["panics"], label + " host panics")
            expect(reference["panics"], outcome["panics"], label + " kernel panics")
            acquired, released = host["acquired"] or [], host["released"] or []
            expect(outcome["acquired"], list(range(len(acquired))), label + " acquisitions")
            expect([acquired[i] for i in outcome["released"]], released, label + " kernel releases")
            expect(released, ["__release_" + name for name in expected], label + " release order")
            births, deaths = Counter(acquired), Counter(released)
            counts = {k: [births[k], deaths[k]] for k in births.keys() | deaths.keys()}
            expect(reference["counts"], counts, label + " reference counts")
            print(source.name, fn, disposition, outcome["panics"], released)
        expect_diagnostic(exe, FIXTURE, "overlap", "UNSUPPORTED", "overlapping named owners")
        expect_diagnostic(exe, hostless, "hidden", "UNSUPPORTED", "public entry")
        rejected = context_case / "reject.pr"
        expect_diagnostic(exe, rejected, "entry", "E0222",
                          "frame context cannot call a function guaranteed only for serial")
        serial = tmp / "serial.pr"
        serial.write_text(rejected.read_text().replace("entry() in frame", "entry() in serial"))
        expect_diagnostic(exe, serial, "entry", "UNSUPPORTED", "no destructor context bound")
        # The unselected arm still requires both cleanup effects.
        bad = json.loads(run(exe, FIXTURE, "branch"))
        bad["effects"] = bad["authority"] = []
        expect(lean(bad), {"status": "rejected", "disposition": "unexecuted"}, "cleanup budget")


if __name__ == "__main__":
    main()
