"""Accounting and isolation controls, independent of the model and compiler."""
import unittest
from unittest.mock import patch

import pilot


class Scoring(unittest.TestCase):
    def setUp(self):
        self.plan = dict(model="example", reasoning="fixed", max_tokens=50, seconds=5,
                         repairs=3, attempts=["baseline-inventory-1", "candidate-inventory-1"],
                         salts={"inventory": 147})
        self.trace = dict(model="example", reasoning="fixed", id="baseline-inventory-1",
                          elapsed_ms=1200, rounds=[
                              dict(body="wrong", input_tokens=8, output_tokens=2),
                              dict(body="right", input_tokens=16, output_tokens=4),
                          ])

    @staticmethod
    def answer(plan, config, name, body, salt, cache):
        correct = not salt or body == "right"
        return dict(accepted=correct, behavior_passed=correct, failure=None if correct else "behavior",
                    compiler_ms=2, compiler_calls=1, salt=salt)

    def test_scoring_keeps_private_results_out_of_feedback_and_costs(self):
        with patch.object(pilot, "evaluate", self.answer):
            row = pilot.score(self.plan, self.trace)
        self.assertFalse(row["first"]["accepted"])
        self.assertTrue(row["final"]["accepted"])
        self.assertEqual([r["salt"] for r in row["public"]], [0, 0])
        self.assertEqual((row["repairs"], row["compiler_ms"], row["compiler_calls"]), (1, 4, 2))
        summary = pilot.summarize(self.plan, {self.trace["id"]: row})
        self.assertFalse(summary["complete"])
        self.assertEqual(summary["configurations"]["baseline"]["tokens_per_accepted"], 30)
        self.assertIsNone(summary["configurations"]["candidate"]["tokens_per_accepted"])

    def test_failed_attempts_contribute_costs_and_pairs_use_behavior(self):
        with patch.object(pilot, "evaluate", self.answer):
            rows = {key: pilot.score(self.plan, dict(self.trace, id=key)) for key in self.plan["attempts"]}
        rows["baseline-inventory-1"]["final"].update(accepted=False, failure="proof")
        summary = pilot.summarize(self.plan, rows)
        self.assertTrue(summary["complete"])
        self.assertEqual(summary["paired"]["baseline"]["ties"], 1)
        self.assertEqual(summary["configurations"]["baseline"]["input_tokens"], 24)
        self.assertEqual(summary["configurations"]["baseline"]["failures"]["proof"], 1)

    def test_budget_and_metadata_cannot_silently_change(self):
        for edit in (dict(model="changed"), dict(rounds=[]), dict(rounds=self.trace["rounds"] * 3)):
            with self.assertRaises(ValueError):
                pilot.score(self.plan, dict(self.trace, **edit))
        for edit in (dict(max_tokens=29), dict(seconds=1)):
            with patch.object(pilot, "evaluate", self.answer):
                row = pilot.score(dict(self.plan, **edit), self.trace)
            self.assertEqual(row["final"]["failure"], "budget")
            self.assertFalse(row["final"]["accepted"])

    def test_policy_isolation(self):
        p = pilot.POLICIES["inventory"]
        for body in ("used } fn extra() {", "print(used)", "used --", "used //", "used; while true do"):
            with self.assertRaises(ValueError):
                pilot.assemble(p, False, body)
        for cfg in pilot.CONFIGS:
            item = pilot.prompt(self.plan, f"{cfg}-inventory-1")
            self.assertIn("__BODY__", item["source"])
            self.assertNotIn("salts", item)
            self.assertNotIn("correct", item)


if __name__ == "__main__":
    unittest.main()
