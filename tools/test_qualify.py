"""Negative controls for release evidence. No external executables are needed."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import qualify


class QualificationTests(unittest.TestCase):
    def test_readme_requires_one_complete_nonempty_example_per_language(self):
        source = "fn init(app: AppScope) {}\n"
        block = f"```pristine\n{source}```\n"
        commands = "```sh\npristine init . --realm dual\n```\n"
        self.assertEqual(qualify.readme_block(commands + block, "pristine"), source)
        for invalid in ("", block + block, "```pristine\n  \n```", "```pristine\n" + source,
                        "```pristine\n" + source + commands):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(RuntimeError, "README.md"):
                qualify.readme_block(commands + invalid, "pristine")

    def test_diagnostics_require_exact_utf8_spans_multiplicity_and_facts(self):
        with tempfile.TemporaryDirectory() as work:
            case = Path(work)
            (case / "reject.pr").write_text("雪\n🍵 false", encoding="utf-8")
            (case / "expected.tsv").write_text("E0201\t2\tfalse\n", encoding="utf-8")
            span = dict(line=2, column=3, start=9, end=14)
            diagnostic = dict(code="E0201", file="reject.pr", precision="exact", span=span,
                              facts=dict(kind="type_mismatch", actual="bool", expected="int"))
            self.assertEqual(qualify.check_diagnostics(case, [diagnostic]), {"type_mismatch": 1})
            for invalid in ([], [diagnostic, diagnostic], [dict(diagnostic, precision="approximate")],
                            [dict(diagnostic, span=dict(span, start=4))], [dict(diagnostic, code="E0202")],
                            [dict(diagnostic, facts=dict(kind="type_mismatch"))]):
                with self.subTest(case=invalid), self.assertRaises(RuntimeError):
                    qualify.check_diagnostics(case, invalid)

    def test_partial_duplicate_empty_or_wrong_backend_cannot_pass(self):
        rows = [dict(index=i, status="passed", root=True) for i in (0, 3)]
        data = dict(backend="r-engine", profile="dev", optimize=0, root_only=True, fail_empty=True,
                    completed=2, passed=2, selected=2, root_selected=2, failed=0, tests=rows)
        self.assertEqual(qualify.completed_tests(data, "r-engine", "dev", 0), rows)
        for edit in (dict(completed=1), dict(backend="lune"), dict(backend="reference"), dict(failed=1), dict(root_selected=1),
                     dict(profile="release"), dict(optimize=2), dict(root_only=False), dict(fail_empty=False),
                     dict(tests=[rows[0], rows[0]]), dict(tests=[rows[0], dict(rows[1], status="failed")]),
                     dict(completed=0, passed=0, selected=0, root_selected=0, tests=[])):
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                qualify.completed_tests(dict(data, **edit), "r-engine", "dev", 0)

    def test_release_default_and_explicit_runners_are_distinct(self):
        profiles = {(b, p): flags for b, p, _, flags in qualify.TEST_PROFILES}
        self.assertEqual(profiles["r-engine", "release"], ("--release",))
        self.assertEqual(profiles["lune", "release"], ("--backend", "lune", "--release"))
        for backend in ("r-engine", "lune"):
            self.assertEqual(profiles[backend, "dev"], ("--backend", backend, "--optimize", "0"))

    def test_strict_check_requires_every_linked_script_and_real_directives(self):
        run = object.__new__(qualify.Qualification)
        run.analysis = {}
        src = '<ProtectedString name="Source">--!strict\nreturn 1</ProtectedString>'
        one = '<Item class="ModuleScript"><Properties>' + src + '</Properties></Item>'
        other = one.replace("ModuleScript", "LocalScript")
        place = "<roblox>" + one + other + "</roblox>"
        self.assertEqual(qualify.place_sources(place, 2), ["--!strict\nreturn 1"] * 2)
        for invalid in (place.replace(one, ""), place.replace(src, ""), place.replace(src, src + src),
                        place.replace("return 1", "return getfenv()")):
            with self.subTest(xml=invalid), self.assertRaises(RuntimeError):
                qualify.place_sources(invalid, 2)
        for code in ("", "--!nonstrict\nreturn 1", "local x = 1\n--!strict\nreturn x",
                     "--!strict\n--!nocheck\nreturn 1", "--!nolint\n--!strict\nreturn 1",
                     "--!strict\n--!nonstrict\nreturn 1"):
            with self.subTest(source=code), self.assertRaises(RuntimeError):
                run.analyze("missing-directive", code)

    def test_dev_backend_cannot_silently_run_different_tests(self):
        run = object.__new__(qualify.Qualification)
        run.tests = {}
        def result(profile):
            backend, mode, level, _ = profile
            row = dict(index=1, name="different" if mode == "dev" else "charge", status="passed",
                       root=True, kind="test")
            return {"result": dict(backend=backend, profile=mode, optimize=level, root_only=True,
                                   fail_empty=True, selected=1, root_selected=1, completed=1, passed=1,
                                   failed=0, tests=[row])}
        run.report = Mock(side_effect=[{}, {"result": {"summary": {"issues": 0, "loc": 1}}},
                                       *map(result, qualify.TEST_PROFILES)])
        with self.assertRaises(RuntimeError):
            run.package(Path("example"))

    def test_linked_runner_checks_level_and_digest_across_both_builds(self):
        run = object.__new__(qualify.Qualification)
        run.lune = "lune"
        run.scenarios, run.linked_traces = [], {}
        response = dict(schema_version=1, name="reef_relay", outcome="passed",
                        completed=True, shutdown=True, omitted=0, result={"corrected": 4})

        def play(level, reported, digest):
            payload = dict(response, level=reported, schedule=dict(pending=0, digest=digest))
            run.external = Mock(return_value=Mock(stdout=json.dumps(payload)))
            run.linked("place", level, "driver", "reef_relay", {"corrected": 4})
            self.assertEqual(run.external.call_args.args[4], str(level))

        play(0, 0, "a" * 64)
        for level, reported, digest in [(0, 0, "a" * 64), (2, 0, "a" * 64), (2, 2, None),
                                        (2, 2, "z" * 64), (2, 2, "b" * 64)]:
            with self.subTest(level=level, reported=reported, digest=digest), self.assertRaises(RuntimeError):
                play(level, reported, digest)
        play(2, 2, "a" * 64)
        self.assertEqual(run.linked_traces["reef_relay"]["levels"], [0, 2])
        self.assertEqual(len(run.scenarios), 2)

    def test_solver_v2_must_succeed_without_diagnostics(self):
        run = object.__new__(qualify.Qualification)
        run.analyzer = "luau-analyze"
        run.analysis = {}
        with tempfile.TemporaryDirectory() as work:
            run.work = run.linked_dir = Path(work)
            for linked in (True, False):
                for bad in (Mock(stdout="", stderr="LocalUnused: unused"),
                            Mock(stdout="diagnostic", stderr=""), RuntimeError("TypeError")):
                    run.external = Mock(side_effect=[bad])
                    with self.subTest(linked=linked, bad=bad), self.assertRaisesRegex(RuntimeError, "SolverV2"):
                        run.analyze("fixture", "--!strict\nlocal x = 1", linked=linked)
                    run.external.assert_called_once_with("luau-analyze", "-j1", "--mode=strict",
                                                         "--fflags=LuauSolverV2=true", run.work / "module.luau")
        self.assertFalse(run.analysis)

    def test_strict_source_must_compile_at_every_optimization_level(self):
        run = object.__new__(qualify.Qualification)
        run.analyzer, run.compiler = "luau-analyze", "luau-compile"
        run.analysis = {}
        src = "--!strict\nreturn 1"
        clean = Mock(stdout="", stderr="")
        bytecode = Mock(stdout=b"\x09bytecode", stderr=b"")
        with tempfile.TemporaryDirectory() as work:
            run.work = Path(work)
            run.linked_dir = run.work / "linked"
            run.linked_dir.mkdir()
            for bad in (Mock(stdout=b"", stderr=b""), Mock(stdout=b"\x00error", stderr=b""),
                        Mock(stdout=b"\x09", stderr=b"diagnostic"), RuntimeError("CompileError")):
                run.external = Mock(side_effect=[clean, bytecode, bytecode, bad])
                with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                    run.analyze("fixture", src)
                self.assertFalse(run.analysis)
            run.external = Mock(side_effect=[clean, bytecode, bytecode, bytecode])
            run.analyze("fixture", src, linked=True)
            module = run.linked_dir / "module.luau"
            self.assertEqual(run.external.call_args_list[0].args, (
                "luau-analyze", "-j1", "--mode=strict", "--fflags=LuauSolverV2=true", module))
            calls = run.external.call_args_list[1:]
            self.assertEqual([c.args[2] for c in calls], ["-O0", "-O1", "-O2"])
            for call in calls:
                self.assertEqual(call.args[:2], ("luau-compile", "--binary"))
                self.assertTrue(call.kwargs["binary"])
                self.assertEqual(call.args[-1].read_text(), src)
        self.assertEqual(run.analysis, {"fixture": []})

    def test_property_campaigns_require_equal_coverage_for_identical_seeds(self):
        run = object.__new__(qualify.Qualification)
        run.args = Mock(seed="42", property_runs=2)
        run.command = run.analyze = Mock()
        row = dict(index=2, name="round trip", status="passed", root=True, kind="property")
        tests = [{"result": dict(backend=backend, profile=profile, optimize=level, root_only=True,
                                 fail_empty=True, selected=1, root_selected=1, completed=1, passed=1,
                                 failed=0, tests=[row])} for backend, profile, level, _ in qualify.TEST_PROFILES]
        dev = dict(mode="properties", properties=1, backend="both", seed="42", profile="dev",
                   optimize=0, runs=2, completed=2, trials_per_backend=16)
        release = dict(dev, profile="release", optimize=2)
        for edit in (dict(profile="dev"), dict(seed="43"), dict(completed=1), dict(trials_per_backend=15)):
            run.tests, run.properties = {}, {}
            run.report = Mock(side_effect=[{}, {"result": {"summary": {"issues": 0, "loc": 1}}},
                                           *tests, {"result": dev}, {"result": dict(release, **edit)}])
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                run.package(Path("example"))
            self.assertFalse(run.properties)

    def test_runner_requires_matching_cli_reports_under_both_exit_codes(self):
        run = object.__new__(qualify.Qualification)
        run.version = "test"
        envelope = dict(schema_version=1, command="lint", compiler_version="test", outcome="ok")
        run.command = Mock()
        for outcome in ("ok", "failed"):
            good = dict(envelope, outcome=outcome)
            run.command.return_value = json.dumps(good)
            self.assertEqual(run.report("lint", outcome=outcome), good)
            for edit in (dict(schema_version=0), dict(command="build"), dict(compiler_version="old"),
                         dict(outcome="inconclusive")):
                run.command.return_value = json.dumps(dict(good, **edit))
                with self.subTest(edit=edit, outcome=outcome), self.assertRaises(RuntimeError):
                    run.report("lint", outcome=outcome)

    def test_signal_is_never_an_expected_rejection(self):
        run = object.__new__(qualify.Qualification)
        run.environment = {}
        run.work = Path(".")
        with patch.object(qualify.subprocess, "run") as call:
            call.return_value = Mock(returncode=-6, stdout="", stderr="aborted")
            with self.assertRaises(RuntimeError):
                run.external("compiler", outcome="failed")
            call.return_value.returncode = 1
            self.assertEqual(run.external("compiler", outcome="failed").returncode, 1)


if __name__ == "__main__":
    unittest.main()
