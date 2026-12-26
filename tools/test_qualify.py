"""Negative controls for release evidence. No external executables are needed."""
import json
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

import qualify


class QualificationTests(unittest.TestCase):
    def test_partial_duplicate_empty_or_wrong_backend_cannot_pass(self):
        rows = [dict(index=i, status="passed", root=True) for i in (0, 3)]
        data = dict(backend="lune", completed=2, passed=2, selected=2, root_selected=2, failed=0, tests=rows)
        self.assertEqual(qualify.completed_tests(data, "lune"), rows)
        for edit in (dict(completed=1), dict(backend="reference"), dict(failed=1), dict(root_selected=1),
                     dict(tests=[rows[0], rows[0]]), dict(tests=[rows[0], dict(rows[1], status="failed")]),
                     dict(completed=0, passed=0, selected=0, root_selected=0, tests=[])):
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                qualify.completed_tests(dict(data, **edit), "lune")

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
