"""Exercise a copied compiler offline, without relying on the source checkout as its working directory."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "crates/pristine/tests/fixtures"
DEMONSTRATIONS = {
    "daily-rewards": "Day 2 balance 1,150 coins, next claim in 00:01:30",
    "expense-report": "Lunch 8.25\nTrain 9.99",
    "harbor-ferry": "Lina chegou ao cais 3 em 6 s",
    "reef-patrol": "Diver cells 9 and 2, carry 50 ms",
    "treasure-haul": "Found shell, retry shell, XP 25, receipts 1",
}
PLACES = {
    "content-contracts": ("content", None),
    "keyed-ui": ("scores", "scoped"),
    "native-ui": ("hud", "scoped_demo"),
    "dive-steering": ("dive", None),
    "reef-relay": ("relay", None),
}
PROFILES = ((), ("--release",))


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def completed_tests(data, backend):
    count = data["selected"]
    require(data["backend"] == backend and data["completed"] == data["passed"] == len(data["tests"]) == count > 0
            and data["failed"] == 0 and data["root_selected"] == count
            and len({t["index"] for t in data["tests"]}) == count
            and all(t["root"] is True and t["status"] == "passed" for t in data["tests"]), data)
    return data["tests"]


class Qualification:
    def __init__(self, work, args):
        self.args = args
        self.work = work
        self.cli = work / "bin/pristine"
        self.cli.parent.mkdir()
        shutil.copy2(args.compiler, self.cli)
        self.lune = ROOT / "tools/.bin/lune"
        self.analyzer = ROOT / "tools/.bin/luau-analyze"
        rojo = shutil.which("rojo")
        require(rojo, "Rojo must be on PATH")
        self.tools = {"pristine": self.cli, "lune": self.lune, "luau-analyze": self.analyzer, "rojo": Path(rojo)}
        self.environment = {k: v for k, v in os.environ.items() if not k.startswith("PRISTINE_")}
        self.environment.update(PRISTINE_API_DUMP_OFFLINE="1", PRISTINE_LUNE=str(self.lune),
                                PRISTINE_ROJO=rojo, PRISTINE_PROOF_CACHE="off", HOME=str(work))
        self.commands = Counter()
        source = (ROOT / "crates/pristine/Cargo.toml").read_text()
        self.version = re.search(r'^version = "([^"]+)"$', source, re.M)[1]
        reported = self.command("--version").strip()
        require(reported == "pristine " + self.version, ("wrong compiler", reported, self.version))
        self.tests = {}
        self.properties = {}
        self.scenarios = []

    def external(self, *args, outcome="ok", timeout=60):
        proc = subprocess.run(args, cwd=self.work, env=self.environment, capture_output=True,
                              timeout=timeout, text=True)
        require(proc.returncode >= 0 and (proc.returncode == 0) == (outcome == "ok"),
                (args, proc.returncode, proc.stderr[-1000:], proc.stdout[-2000:]))
        return proc

    def command(self, name, *args, **kwargs):
        self.commands[name] += 1
        return self.external(self.cli, name, *args, **kwargs).stdout

    def report(self, name, *args, outcome="ok", timeout=60):
        raw = self.command(name, *args, "--json=v1", outcome=outcome, timeout=timeout)
        data = json.loads(raw)
        require(data["compiler_version"] == self.version and data["schema_version"] == 1
                and data["command"] == name and data["outcome"] == outcome, (name, args, data))
        return data

    def package(self, path, *, library=False):
        self.report("check", path)
        options = () if library else ("--metrics-only", "--include-tests")
        metrics = self.report("lint", path, *options)["result"]["summary"]
        require(metrics["issues"] == 0 and metrics["loc"] > 0, (path, metrics))
        rows = []
        for flags, backend in zip(PROFILES, ("reference", "lune")):
            report = self.report("test", path, "--root-only", "--fail-empty", *flags)
            rows.append(completed_tests(report["result"], backend))
            if library:
                code = self.command("emit", path, *flags)
                require("--!strict" in code.splitlines()[:3], (path, flags))
                module = self.work / "module.luau"
                module.write_text(code)
                process = self.external(self.analyzer, module)
                require(not (process.stderr or process.stdout), (path, process.stderr, process.stdout))
        require(rows[0] == rows[1], (path, rows))
        self.tests[str(path)] = len(rows[0])
        count = sum(t["kind"] == "property" for t in rows[0])
        if count:
            runs = self.args.property_runs
            record = self.report("fuzz", path, "--seed", self.args.seed, "--runs", str(runs),
                                 "--backend", "both", "--release", timeout=max(90, 5 * runs))["result"]
            require(record["properties"] == count and record["backend"] == "both"
                    and record["completed"] == record["runs"] == runs and record["trials_per_backend"] > 0,
                    (path, record))
            self.properties[str(path)] = record["trials_per_backend"]

    def build(self, root, layout, output, flags, dual):
        project = (root / "server", "--client", root / "client") if dual else (root,)
        data = self.report("build", *project, "--rojo", root / layout, *flags, "-o", output)["result"]
        require(data["linked"] and len(data["profiles"]) == (2 if dual else 1)
                and all(p["release"] == bool(flags) for p in data["profiles"])
                and (self.work / output).stat().st_size > 0, (root, data))

    def linked(self, place, path, name, checks):
        raw = self.external(self.lune, "run", ROOT / "tools/linked-runner.luau",
                            place, "2", path).stdout
        data = json.loads(raw)
        require(data["schema_version"] == 1 and data["name"] == name and data["outcome"] == "passed"
                and data["completed"] is True and data["shutdown"] is True and data["omitted"] == 0
                and all(data["result"].get(k) == v for k, v in checks.items()), (place, data))
        self.scenarios.append((str(place), name))

    def templates(self):
        debit = Path("debit.pr")
        (self.work / debit).write_text((ROOT / "README.md").read_text().split("```pristine\n", 1)[1]
                                      .split("```", 1)[0])
        self.package(debit)
        require(self.command("run", debit, "debit", "10", "10").strip() == "0", "readme")
        self.command("emit", debit, "-o", "debit.luau")
        for realm in ("shared", "client", "server", "dual"):
            root = Path("templates", realm)
            self.command("init", root, "--realm", realm)
            if realm == "dual":
                self.build(root, "default.project.json", "dual.rbxlx", ("--release",), True)
            else:
                self.package(root)

    def packages(self):
        names = self.command("std").splitlines()
        expected = sorted(p.parent.name for p in (ROOT / "std").glob("*/pristine.toml"))
        require(names == expected and names, ("std", names, expected))
        ignore = shutil.ignore_patterns(".pristine", "target")
        shutil.copytree(ROOT / "std", self.work / "std", ignore=ignore)
        for name in names:
            root = Path("std", name)
            require(self.command("std", name) == (self.work / root / "src/lib.pr").read_text(), name)
            self.command("resolve", root, "--offline")
            self.package(root, library=True)
        # From this point on the private install has no standard package sources.
        shutil.rmtree(self.work / "std")
        shutil.copytree(ROOT / "examples", self.work / "examples", ignore=ignore)
        for path in sorted((self.work / "examples").glob("*.pr")):
            self.package(path.relative_to(self.work))
        dirs = {p.name for p in (self.work / "examples").iterdir() if p.is_dir()}
        require(dirs == DEMONSTRATIONS.keys() | PLACES.keys(), ("example coverage", dirs))
        for name, output in DEMONSTRATIONS.items():
            root = Path("examples", name)
            lock = self.work / root / "pristine.lock"
            old = lock.read_bytes()
            self.command("resolve", root, "--offline")
            lock.unlink()
            self.command("resolve", root)
            require(lock.read_bytes() == old, ("changed lock", root))
            self.command("resolve", root, "--offline")
            self.package(root)
            for flags in PROFILES:
                require(self.command("run", root, "demo", *flags).strip() == output, (root, flags))
        for name, (layout, demo) in PLACES.items():
            root = Path("examples", name)
            for flags in PROFILES:
                place = name + ("-release" if flags else "-dev") + ".rbxlx"
                self.build(root, layout + ".project.json", place, flags, (self.work / root / "server").is_dir())
                if demo:
                    self.command("run", root, demo, "--backend", "lune", *flags)
                if name == "dive-steering":
                    self.linked(place, FIXTURES / "steering/place.luau", "steering", {"casts": 4})
                if name == "reef-relay":
                    self.linked(place, self.work / root / "immediate.luau", "reef_immediate", {"best": 12, "rank": 1})
                    self.linked(place, self.work / root / "play.luau", "reef_relay",
                                {"corrected": 4, "savedBest": 6, "afterRestart": 1, "other": 2})
        return names

    def negative_controls(self):
        lint = self.report("lint", "examples/daily-rewards", "--max-cc", "8", outcome="failed")
        require(any(d["code"] == "L0003" and d["facts"]["actual"] == 10 for d in lint["diagnostics"]), lint)
        path = self.work / "seeded.pr"
        shutil.copyfile(FIXTURES / "properties/seeded.pr", path)
        args = ("fuzz", path.name, "--seed", "42", "--runs", "1")
        failed = self.report(*args, outcome="failed")
        result = failed["result"]
        require(result["tests"][0]["inputs"]["n"]["value"] == 2646645908401725, result)
        replay = result["replay"]["argv"]
        require(replay[:2] == ["pristine", "fuzz"] and replay[-1] == "--json=v1", replay)
        require(self.report(*replay[1:-1], outcome="failed") == failed, "counterexample replay changed")
        path.write_text(path.read_text() + "\n// edit\n")
        stale = self.report(*replay[1:-1], outcome="invalid_input")
        require(stale["result"]["completed"] == 0 and stale["result"]["replay"]["supported"] is False
                and stale["diagnostics"][0]["facts"]["issue"] == "stale_replay", stale)

    def run(self):
        hashes = {name: sha(path) for name, path in self.tools.items()}
        self.templates()
        names = self.packages()
        self.negative_controls()
        n = self.args.compiler_runs
        result = self.report("fuzz", "--seed", self.args.seed, "--runs", str(n),
                             timeout=max(120, n * 10))["result"]
        require(result["mode"] == "compiler" and result["completed"] == result["runs"] == n
                and result["programs"] == n * 216 and result["comparisons"] == n * 216 * 18 * 6
                and result["profiles"] == ["dev", "release"] and result["optimize"] == [0, 1, 2], result)
        require(hashes == {name: sha(path) for name, path in self.tools.items()}, "tool changed during run")
        totals = {"commands": sum(self.commands.values()), "libraries": len(names), "projects": len(self.tests),
                  "tests_per_backend": sum(self.tests.values()), "linked": len(self.scenarios),
                  "fuzzed_projects": len(self.properties), "trials_per_backend": sum(self.properties.values())}
        return {"version": self.version, "sha256": hashes, "totals": totals, "commands": dict(self.commands),
                "libraries": names, "linked": self.scenarios, "tests_per_backend": self.tests,
                "property_runs": self.args.property_runs, "trials_per_backend": self.properties,
                "negative_controls": ["lint_cc", "shrunk_failure", "replay", "stale_replay"],
                "differential": result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--seed", default="20261204")
    parser.add_argument("--compiler-runs", default=1, type=int)
    parser.add_argument("--property-runs", default=1, type=int)
    args = parser.parse_args()
    if args.compiler_runs < 1 or args.property_runs < 1:
        parser.error("run counts must be positive")
    with tempfile.TemporaryDirectory(prefix="pristine installed ") as tmp:
        result = Qualification(Path(tmp), args).run()
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
