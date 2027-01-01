"""Exercise a copied compiler offline, without relying on the source checkout as its working directory."""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from xml.etree import ElementTree

import release_archive
from release_archive import sha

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
OPTIMIZATIONS = (0, 1, 2)
TEST_PROFILES = (
    ("reference", "reference", None, ("--backend", "reference")),
    ("r-engine", "dev", 0, ("--backend", "r-engine", "--optimize", "0")),
    ("r-engine", "release", 2, ("--release",)),
    ("lune", "dev", 0, ("--backend", "lune", "--optimize", "0")),
    ("lune", "release", 2, ("--backend", "lune", "--release")),
)
ROBLOX_GLOBALS = [
    "game", "task", "warn", "require", "Instance", "Enum", "Random", "RaycastParams", "OverlapParams", "TweenInfo", "PhysicalProperties",
    "Color3", "Vector2", "Vector3", "CFrame", "UDim", "UDim2", "Font", "NumberSequence", "NumberSequenceKeypoint",
]
REPAIR_KIND = {"E0201": "type_mismatch", "E0222": "effects", "E0230": "ownership", "E0232": "ownership"}
REPAIR_FIELDS = {
    "type_mismatch": {"expected", "actual"},
    "ownership": {"binding", "issue", "prior_move"},
    "effects": {"required_effects", "declared_effects", "required_context", "failure_context"},
}


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def readme_block(markdown, language):
    lines = markdown.splitlines()
    fence = f"```{language}"
    require(lines.count(fence) == 1, f"expected one {language} block in README.md")
    start = lines.index(fence) + 1
    end = next((i for i in range(start, len(lines)) if lines[i].startswith("```")), None)
    require(end is not None and lines[end] == "```", f"unterminated {language} block in README.md")
    code = "\n".join(lines[start:end]) + "\n"
    require(code.strip(), f"empty {language} block in README.md")
    return code


def completed_tests(data, backend, profile, optimize):
    count = data["selected"]
    require(data["backend"] == backend and data["profile"] == profile and data["optimize"] == optimize
            and data["root_only"] is True and data["fail_empty"] is True
            and data["completed"] == data["passed"] == len(data["tests"]) == count > 0
            and data["failed"] == 0 and data["root_selected"] == count
            and len({t["index"] for t in data["tests"]}) == count
            and all(t["root"] is True and t["status"] == "passed" for t in data["tests"]), data)
    return data["tests"]


def check_diagnostics(case, diagnostics):
    """Match the frozen TSV fixtures against v1 spans and repair facts."""
    lines = (case / "reject.pr").read_bytes().splitlines(keepends=True)
    expected = Counter()
    for row in (case / "expected.tsv").read_text(encoding="utf-8").splitlines():
        code, line_text, needle = row.split("\t", 2)
        line = int(line_text)
        require(0 < line <= len(lines) and needle, (case, row))
        content = lines[line - 1].decode("utf-8")
        column = content.find(needle)
        require(column >= 0 and column == content.rfind(needle), (case, row))
        start = sum(map(len, lines[:line - 1])) + len(content[:column].encode("utf-8"))
        expected[code, line, column + 1, start, start + len(needle.encode("utf-8"))] += 1
    require(expected, ("missing diagnostic expectations", case))
    kinds = Counter()
    for entry in diagnostics:
        span = entry["span"]
        key = (entry["code"], span["line"], span["column"], span["start"], span["end"])
        require(entry["file"] == "reject.pr" and entry["precision"] == "exact" and expected[key] > 0,
                (case, entry, expected))
        expected[key] -= 1
        kind = REPAIR_KIND.get(entry["code"])
        if kind:
            facts = entry["facts"]
            require(facts.get("kind") == kind and REPAIR_FIELDS[kind] <= facts.keys(), (case, facts))
            kinds[kind] += 1
    require(not any(expected.values()), ("missing diagnostics", case, +expected))
    return kinds


def place_sources(xml, expected):
    scripts = [item for item in ElementTree.fromstring(xml).iter("Item")
               if item.get("class") in {"Script", "LocalScript", "ModuleScript"}]
    require(len(scripts) == expected, ("unexpected script count", len(scripts), expected))
    sources = []
    for item in scripts:
        nodes = item.findall("./Properties/*[@name='Source']")
        require(len(nodes) == 1 and nodes[0].text, ("missing or duplicate script source", item.attrib))
        code = nodes[0].text
        require("getfenv" not in code, "linked script uses getfenv")
        for hook in ("__provide(", "testServiceHost", "mockServices", "simulated lost reply", "@lune/"):
            require(hook not in code, ("linked script includes test host", hook))
        sources.append(code)
    return sources


class Qualification:
    def __init__(self, work, args):
        self.args = args
        self.work = work
        suffix = ".exe" if os.name == "nt" else ""
        self.cli = work / "bin" / ("pristine" + suffix)
        self.cli.parent.mkdir()
        self.archive = None
        if args.compiler.name.endswith((".tar.gz", ".zip")):
            self.archive = release_archive.install(args.compiler, self.cli)
        else:
            shutil.copy2(args.compiler, self.cli)
        self.lune = ROOT / "tools/.bin" / ("lune" + suffix)
        self.r_engine = ROOT / "tools/.bin" / ("r-engine" + suffix)
        self.analyzer = ROOT / "tools/.bin" / ("luau-analyze" + suffix)
        self.compiler = ROOT / "tools/.bin" / ("luau-compile" + suffix)
        require(self.compiler.is_file() and self.analyzer.is_file(), "run tools/setup-luau-analyze.sh")
        require(self.r_engine.is_file(), "run tools/setup-r-engine.sh")
        rojo = shutil.which("rojo")
        require(rojo, "Rojo must be on PATH")
        self.tools = {"pristine": self.cli, "r-engine": self.r_engine, "lune": self.lune, "luau-analyze": self.analyzer,
                      "luau-compile": self.compiler, "rojo": Path(rojo)}
        self.environment = {k: v for k, v in os.environ.items() if not k.startswith("PRISTINE_")}
        self.environment.update(PRISTINE_API_DUMP_OFFLINE="1", PRISTINE_LUNE=str(self.lune),
                                PRISTINE_R_ENGINE=str(self.r_engine),
                                PRISTINE_ROJO=rojo, PRISTINE_PROOF_CACHE="off",
                                PRISTINE_TEST_CACHE=str(work / "test-cache"), HOME=str(work))
        self.commands = Counter()
        require(self.external(self.r_engine, "--version").stdout.strip() == "r-engine 0.41.0",
                "run tools/setup-r-engine.sh to install the pinned r-engine release")
        self.version = release_archive.version()
        reported = self.command("--version").strip()
        require(reported == "pristine " + self.version, ("wrong compiler", reported, self.version))
        self.tests = {}
        self.properties = {}
        self.scenarios = []
        self.linked_traces = {}
        self.analysis = {}
        self.linked_dir = work / "linked"
        self.linked_dir.mkdir()
        (self.linked_dir / ".luaurc").write_text(json.dumps({"globals": ROBLOX_GLOBALS}))

    def external(self, *args, outcome="ok", timeout=60, binary=False):
        proc = subprocess.run(args, cwd=self.work, env=self.environment, capture_output=True,
                              timeout=timeout, text=not binary)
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

    def analyze(self, label, code, *, linked=False):
        require(label not in self.analysis, ("duplicate source", label))
        directives = []
        for line in code.splitlines():
            if not line.startswith("--!"):
                break
            directives.append(line)
        require("--!strict" in directives and not any(
            d.startswith(("--!nocheck", "--!nonstrict", "--!nolint")) for d in directives
        ), ("missing strict mode or suppressed diagnostics", label))
        module = (self.linked_dir if linked else self.work) / "module.luau"
        module.write_text(code, encoding="utf-8")
        try:
            proc = self.external(self.analyzer, "-j1", "--mode=strict", "--fflags=LuauSolverV2=true", module)
        except RuntimeError as err:
            raise RuntimeError(f"strict analysis failed for {label} (SolverV2)") from err
        diagnostics = (proc.stdout + proc.stderr).replace(str(module), label).splitlines()
        require(not diagnostics, (label, "SolverV2", diagnostics))
        # Analysis alone cannot detect register and upvalue exhaustion. Compile
        # the exact script, including entry points not reached by a scenario.
        for level in OPTIMIZATIONS:
            try:
                obj = self.external(self.compiler, "--binary", f"-O{level}", module, binary=True)
            except RuntimeError as err:
                raise RuntimeError(f"Luau compilation failed for {label} at -O{level}") from err
            require(obj.stdout and not obj.stdout.startswith(b"\x00") and not obj.stderr,
                    ("invalid Luau bytecode result", label, level, obj.stderr[:300]))
        self.analysis[label] = diagnostics

    def package(self, path, *, library=False):
        require(str(path) not in self.tests, ("duplicate project", path))
        self.report("check", path)
        options = () if library else ("--include-tests",)
        metrics = self.report("lint", path, *options)["result"]["summary"]
        require(metrics["issues"] == 0 and metrics["loc"] > 0, (path, metrics))
        rows = []
        for backend, profile, optimize, flags in TEST_PROFILES:
            report = self.report("test", path, "--root-only", "--fail-empty", *flags)
            rows.append(completed_tests(report["result"], backend, profile, optimize))
        require(all(row == rows[0] for row in rows), (path, rows))
        for flags in PROFILES:
            label = str(path) + ("/release" if flags else "/dev")
            self.analyze(label, self.command("emit", path, *flags))
        self.tests[str(path)] = len(rows[0])
        count = sum(t["kind"] == "property" for t in rows[0])
        if count:
            runs = self.args.property_runs
            trials = {}
            for profile, level, flags in (("dev", 0, ("--optimize", "0")), ("release", 2, ("--release",))):
                record = self.report("fuzz", path, "--seed", self.args.seed, "--runs", str(runs),
                                     "--backend", "both", *flags, timeout=max(90, 5 * runs))["result"]
                require(record["mode"] == "properties" and record["properties"] == count
                        and record["backend"] == "both" and int(record["seed"]) == int(self.args.seed)
                        and (record["profile"], record["optimize"]) == (profile, level)
                        and record["completed"] == record["runs"] == runs and record["trials_per_backend"] > 0,
                        (path, record))
                trials[profile] = record["trials_per_backend"]
            require(trials["dev"] == trials["release"], (path, trials))
            self.properties[str(path)] = trials["dev"]

    def build(self, root, layout, output, flags, dual):
        project = (root / "server", "--client", root / "client") if dual else (root,)
        level = 2 if "--release" in flags else 0
        data = self.report("build", *project, "--rojo", root / layout, *flags,
                           "--optimize", str(level), "-o", output)["result"]
        require(data["linked"] and len(data["profiles"]) == (2 if dual else 1)
                and all(p["release"] == ("--release" in flags) and p["optimize"] == level for p in data["profiles"])
                and (self.work / output).stat().st_size > 0, (root, data))
        if dual:
            require({p["realm"] for p in data["profiles"]} == {"client", "server"}, data)
        sources = place_sources((self.work / output).read_bytes(), 6 if dual else 2)
        for index, code in enumerate(sources):
            self.analyze(f"{output}/{index}", code, linked=True)
        return level

    def locked_package(self, root):
        lock = self.work / root / "pristine.lock"
        old = lock.read_bytes()
        self.command("resolve", root, "--offline")
        lock.unlink()
        self.command("resolve", root)
        require(lock.read_bytes() == old, ("changed lock", root))
        self.command("resolve", root, "--offline")
        self.package(root)

    def linked(self, place, level, path, name, checks):
        raw = self.external(self.lune, "run", ROOT / "tools/linked-runner.luau",
                            place, str(level), path).stdout
        data = json.loads(raw)
        require(data["schema_version"] == 1 and data["name"] == name and data["outcome"] == "passed"
                and data.get("level") == level
                and data["completed"] is True and data["shutdown"] is True and data["omitted"] == 0
                and all(data["result"].get(k) == v for k, v in checks.items()), (place, data))
        require("schedule" not in data or data["schedule"]["pending"] == 0, (place, name))
        if name == "reef_relay":
            digest = data.get("schedule", {}).get("digest")
            require(isinstance(digest, str) and len(digest) == 64
                    and all(c in "0123456789abcdef" for c in digest), ("missing schedule digest", name))
            trace = self.linked_traces.setdefault(name, {"sha256": digest, "levels": []})
            require(digest == trace["sha256"] and level not in trace["levels"],
                    ("inconsistent linked schedule", name, level, digest, trace))
            trace["levels"].append(level)
        self.scenarios.append((str(place), name))

    def templates(self):
        debit = Path("debit.pr")
        shutil.copyfile(FIXTURES / debit, self.work / debit)
        self.package(debit)
        require(self.command("run", debit, "debit", "10", "10").strip() == "0", "debit")
        self.command("emit", debit, "-o", "debit.luau")
        for realm in ("shared", "client", "server", "dual"):
            root = Path("templates", realm)
            self.command("init", root, "--realm", realm)
            if realm == "dual":
                for part in ("shared", "server", "client"):
                    self.package(root / part)
                for flags in PROFILES:
                    place = "dual-release.rbxlx" if flags else "dual-dev.rbxlx"
                    self.build(root, "default.project.json", place, flags, True)
            else:
                self.package(root)

    def quick_start(self):
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        capabilities = readme_block(readme, "toml").strip()
        source = readme_block(readme, "pristine")
        root = Path(".")
        self.command("init", root, "--realm", "dual")
        server = self.work / root / "server"
        manifest = server / "pristine.toml"
        updated, count = re.subn(r"^capabilities\s*=.*$", lambda _: capabilities,
                                 manifest.read_text(encoding="utf-8"), flags=re.MULTILINE)
        require(count == 1, "expected one capabilities line in the server template")
        manifest.write_text(updated, encoding="utf-8")
        (server / "src/lib.pr").write_text(source, encoding="utf-8")
        event = json.loads(self.command("bindings", "inspect", "SpawnLocation", "Touched", "connect"))
        require(event["native"]["returns"] == ["Connection"], event)
        self.report("check", root / "server", "--client", root / "client", "--rojo", root / "default.project.json")
        module = root / "server.luau"
        self.command("emit", root / "server", "-o", module)
        self.analyze(str(module), (self.work / module).read_text(encoding="utf-8"))
        for flags in PROFILES:
            place = "game.rbxlx" if flags else "game-dev.rbxlx"
            self.build(root, "default.project.json", place, flags, True)

    def packages(self):
        names = self.command("std").splitlines()
        expected = sorted(p.parent.relative_to(ROOT / "std").as_posix()
                          for p in (ROOT / "std").rglob("pristine.toml"))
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
            self.locked_package(root)
            for _, _, _, flags in TEST_PROFILES:
                require(self.command("run", root, "demo", *flags).strip() == output, (root, flags))
        for name, (layout, demo) in PLACES.items():
            root = Path("examples", name)
            dual = (self.work / root / "server").is_dir()
            for package in (["protocol", "client", "server"] if dual else ["."]):
                self.locked_package(root / package)
            for flags in PROFILES:
                place = name + ("-release" if flags else "-dev") + ".rbxlx"
                level = self.build(root, layout + ".project.json", place, flags, dual)
                if demo:
                    self.command("run", root, demo, "--backend", "r-engine", *flags)
                if name == "dive-steering":
                    self.linked(place, level, FIXTURES / "steering/place.luau", "steering", {"casts": 4})
                if name == "reef-relay":
                    self.linked(place, level, self.work / root / "immediate.luau", "reef_immediate", {"best": 12, "rank": 1})
                    self.linked(place, level, self.work / root / "play.luau", "reef_relay",
                                {"corrected": 4, "savedBest": 6, "afterRestart": 1, "other": 2})
        for fixture in ("recovery", "profile-recovery"):
            recovery = Path("tools/studio", fixture)
            shutil.copytree(ROOT / recovery, self.work / recovery, ignore=ignore)
            self.locked_package(recovery)
            for flags in PROFILES:
                place = fixture + ("-release.rbxlx" if flags else "-dev.rbxlx")
                self.build(recovery, "recovery.project.json", place, flags, False)
        for tree in ("templates", "examples", "tools"):
            for manifest in (self.work / tree).rglob("pristine.toml"):
                relative = manifest.parent.relative_to(self.work)
                require(str(relative) in self.tests, ("untested package", relative))
        return names

    def diagnostic_corpus(self):
        root = self.work / "diagnostics"
        shutil.copytree(FIXTURES / "diagnostics", root)
        cases = sorted(case for case in root.iterdir() if case.is_dir())
        require(len(cases) >= 75, "incomplete diagnostic corpus")
        kinds = Counter()
        for case in cases:
            control = self.report("check", case / "control.pr")
            require(control["diagnostics"] == [] and control["result"]["checked"] is True, control)
            reject = self.report("check", case / "reject.pr", outcome="failed")
            kinds.update(check_diagnostics(case, reject["diagnostics"]))
        return {"controls": len(cases), "rejected": len(cases), "repair_facts": dict(kinds)}

    def model_checks(self):
        game = Path("examples/treasure-haul")
        full = self.report("explore", game, "--require-exhaustive")["result"]
        require(full["verdict"] == "exhaustive_pass" and full["stats"]["states"] == 110
                and full["stats"]["transitions"] == 472, full)
        bounded = self.report("explore", game, "--max-depth", "1",
                              "--require-exhaustive", outcome="incomplete")["result"]
        require(bounded["verdict"] == "bounded_pass" and bounded["reason"] == "max_depth", bounded)
        for flags in PROFILES:
            trace = self.report("explore", game, "--trace", "1,0,2,0,1,5,1,2,5",
                                "--confirm-r-engine", *flags)["result"]
            require(trace["verdict"] == "trace_pass" and trace["confirmation"]["status"] == "confirmed", trace)
        fault = self.work / "duplicate.pr"
        shutil.copyfile(FIXTURES / "explore/duplicate.pr", fault)
        sample = self.report("fuzz", fault.name, "--model", "lost confirmation", "--seed", "13",
                             "--runs", "10", "--confirm-r-engine", "--release", outcome="failed")["result"]
        require(sample["verdict"] == "counterexample" and sample["reduction"]["original"] == [1, 1, 0, 1, 1]
                and sample["trace"]["choices"] == [0, 1, 1] and sample["confirmation"]["status"] == "confirmed", sample)
        replay = sample["replay"]["argv"]
        repeated = self.report(*replay[1:-1], outcome="failed")["result"]
        require(repeated["trace"] == sample["trace"] and repeated["failure"] == sample["failure"], repeated)
        return {"chest_recovery": full["stats"], "shrunk_failure": repeated["trace"]["choices"]}

    def schedule_checks(self):
        path = self.work / "ordering.pr"
        shutil.copyfile(FIXTURES / "tasks/ordering.pr", path)
        for _, _, _, flags in TEST_PROFILES:
            self.report("test", path.name, *flags)
            sample = self.report("test", path.name, *flags, "--schedule-seed", "1",
                                 "--schedule-runs", "8", outcome="failed")["result"]
            require(sample["reduction"]["original"] == [0, 0, 1, 0, 1]
                    and sample["reduction"]["prefix"] == [0, 0, 1], sample)
            argv = sample["replay"]["argv"]
            require(argv[:4] == ["pristine", "test", path.name, "--json=v1"], argv)
            replay = self.report("test", path.name, *argv[4:], outcome="failed")["result"]
            require(replay["selected"] == replay["failed"] == 1 and replay["tests"][0]["index"] == 2, replay)
            passing = self.report("test", path.name, *flags, "--test-indices", "0,1,3,4",
                                  "--schedule-seed", "1", "--schedule-runs", "8")["result"]
            require(passing["campaign"]["passed"] == 8 and passing["passed"] == 4, passing)
        return {"prefix": sample["reduction"]["prefix"], "seeds_per_profile": 8}

    def affected_checks(self):
        path = self.work / "selection.pr"
        sample = ('fn bonus()->int { 5 }\nfn pay()->int { bonus()*2 }\n'
                  'test "reward" { assert pay()==10 }\ntest "control" { assert true }\n')
        for _, _, _, flags in TEST_PROFILES:
            path.write_text(sample)
            args = ("test", path.name, *flags, "--affected", "--fail-empty")
            fresh = self.report(*args)["result"]
            require(fresh["passed"] == 2 and fresh["affected"]["cache"] == "saved", fresh)
            unchanged = self.report(*args)["result"]
            require(unchanged["selected"] == 0 and unchanged["affected"]["skipped"] == 2, unchanged)
            path.write_text(sample.replace("{ 5 }", "{ 6 }"))
            changed = self.report(*args, outcome="failed")["result"]
            require(changed["failed"] == changed["selected"] == 1
                    and changed["tests"][0]["index"] == 0 and changed["affected"]["skipped"] == 1, changed)
            argv = changed["replay"]["argv"]
            require("--test-indices" in argv and "--affected" not in argv, argv)
            replay = self.report("test", path.name, *argv[4:], outcome="failed")["result"]
            require(replay["tests"] == changed["tests"], replay)
        return {"eligible": 2, "unchanged_skipped": 2, "after_edit": [0]}

    def negative_controls(self):
        overflow = self.work / "excess-locals.luau"
        overflow.write_text("".join(f"local v{i} = {i}\n" for i in range(201)))
        rejected = self.external(self.compiler, "--binary", "-O0", overflow, binary=True, outcome="failed")
        require(b"CompileError" in rejected.stderr and not rejected.stdout, "Luau local limit control")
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
        self.quick_start()
        names = self.packages()
        require(self.linked_traces and all(t["levels"] == [0, 2] for t in self.linked_traces.values()),
                ("missing linked profile", self.linked_traces))
        diagnostic_corpus = self.diagnostic_corpus()
        self.negative_controls()
        models = self.model_checks()
        schedules = self.schedule_checks()
        affected = self.affected_checks()
        n = self.args.compiler_runs
        result = self.report("fuzz", "--seed", self.args.seed, "--runs", str(n),
                             timeout=max(120, n * 10))["result"]
        require(result["mode"] == "compiler" and int(result["seed"]) == int(self.args.seed)
                and result["completed"] == result["runs"] == n
                and result["programs"] == n * 216 and result["comparisons"] == n * 216 * 18 * 6
                and result["profiles"] == ["dev", "release"] and result["optimize"] == list(OPTIMIZATIONS), result)
        require(hashes == {name: sha(path) for name, path in self.tools.items()}, "tool changed during run")
        totals = {"commands": sum(self.commands.values()), "libraries": len(names), "projects": len(self.tests),
                  "tests_per_backend": sum(self.tests.values()), "linked": len(self.scenarios),
                  "strict_sources": len(self.analysis), "luau_lints": sum(map(len, self.analysis.values())),
                  "bytecode_compilations": len(self.analysis) * len(OPTIMIZATIONS),
                  "fuzzed_projects": len(self.properties), "trials_per_backend": sum(self.properties.values())}
        return {"version": self.version, "sha256": hashes, "archive_sha256": self.archive,
                "totals": totals, "commands": dict(self.commands),
                "libraries": names, "linked": self.scenarios, "tests_per_backend": self.tests,
                "linked_traces": self.linked_traces,
                "test_profiles": [p if b == "reference" else f"{b} {p}" for b, p, _, _ in TEST_PROFILES],
                "luau_lints": {k: v for k, v in self.analysis.items() if v},
                "property_runs": self.args.property_runs, "trials_per_backend": self.properties,
                "property_profiles": ["reference vs r-engine dev", "reference vs r-engine release"],
                "bytecode_optimizations": list(OPTIMIZATIONS),
                "negative_controls": ["luau_local_limit", "lint_cc", "shrunk_failure", "replay", "stale_replay"],
                "models": models, "schedules": schedules, "affected": affected,
                "diagnostic_corpus": diagnostic_corpus, "differential": result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path, help="trusted executable or release archive beside SHA256SUMS")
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
