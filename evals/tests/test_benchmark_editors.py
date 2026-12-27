"""Benchmark invariants. No live model or provider requests."""

import io
import json
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from evals.benchmarks import benchmark_editors as bench


def echo(text):
    return {"model": "echo", "draft": text, "result": text, "issue": "", "edit_ms": 10, "stop_ms": 330}


class BenchmarkTests(unittest.TestCase):
    def test_suites_are_disjoint_and_include_controls_and_edits(self):
        seen = set()
        for name in ("development", "holdout", "audit", "concise"):
            goals = set()
            for case in bench.cases(name):
                source = case["input"]
                self.assertNotIn(source, seen)
                seen.add(source)
                self.assertTrue(source.strip() and case["expected"].strip())
                goals.add((case["id"].partition("-")[0], source == case["expected"]))
            self.assertTrue({(lang, keep) for lang in ("ru", "en") for keep in (True, False)} <= goals)
            self.assertIn(("mix", True), goals)
            if name != "audit":
                self.assertIn(("mix", False), goals)

    def test_fallback_is_never_an_accepted_reply(self):
        for issue, expected in [("Rewrite rejected · numbers changed", "rejected"),
                                ("Groq timed out", "timeout"), ("Editor unavailable", "error")]:
            self.assertEqual(bench.outcome("Hi", "Hi", "Hi", issue), expected)
        self.assertEqual(bench.outcome("Hi", "Hi", "Hi!", ""), "unexpected")
        self.assertEqual(bench.outcome("Hi", "Hi!", "Hi!", ""), "corrected")

    def test_alternatives_only_count_for_accepted_corrections(self):
        case = {"id": "en-alt", "input": "Check it. Check it.", "expected": "Check it.", "alternatives": ["Check it!"]}

        def alternative(text):
            return dict(echo(text), result="Check it!")

        trial, = bench.trials([case], alternative, 1, 42)
        self.assertEqual(trial["outcome"], "corrected")
        for draft, issue, status in [(case["expected"], "", "unexpected"),
                                     (case["input"], "Rewrite rejected", "rejected"),
                                     (case["input"], "Groq timed out", "timeout")]:
            self.assertEqual(bench.outcome(draft, case["expected"], "Check it!", issue, case["alternatives"]), status)

    def test_echo_cannot_score_corrections_and_order_is_reproducible(self):
        cases = bench.cases("development")
        rows = list(bench.trials(cases, echo, 2, 19))
        self.assertEqual(rows, list(bench.trials(cases, echo, 2, 19)))
        self.assertNotEqual([r["id"] for r in rows[:len(cases)]], [r["id"] for r in rows[len(cases):]])
        counts = bench.summary(rows)
        self.assertEqual(counts["corrected"], 0)
        self.assertEqual(counts["missed"], 2 * sum(c["input"] != c["expected"] for c in cases))
        self.assertEqual(counts["variable"], 0)
        self.assertEqual(counts["exact_1s"], counts["preserved"])

    def test_latency_includes_failures_but_fast_fallback_gets_no_credit(self):
        first = dict(echo("Hi"), id="en-test", outcome="preserved", stop_ms=1050)
        second = dict(first, outcome="timeout", stop_ms=950)
        counts = bench.summary([first, second])
        self.assertEqual((counts["exact"], counts["variable"], counts["exact_1s"]), (1, 1, 0))
        self.assertEqual((counts["stop_p50"], counts["stop_p95"]), (1000, 1050))

    def test_case_regression_even_when_another_case_improves(self):
        a = dict(echo("A"), id="en-a", outcome="preserved")
        b = dict(echo("B"), id="ru-b", outcome="missed")
        before = {"label": "a", "editor": "echo", "created": "", "schema": 1, "suite": "dev",
                      "fixture": "same", "recognition_ms": 320, "rows": [a, b]}
        before["repeat"] = 1
        after = dict(before, repeat=2, rows=[dict(b, outcome="corrected"), dict(a, outcome="timeout"), a, b])
        with redirect_stdout(io.StringIO()):
            self.assertEqual(bench.compare(before, after), ["en-a"])
        for key in ("fixture", "recognition_ms", "schema"):
            with self.assertRaises(ValueError):
                bench.compare(before, dict(after, **{key: "different"}))
        with self.assertRaises(ValueError):
            bench.compare(before, dict(after, partial=True))
        with self.assertRaises(ValueError):
            bench.compare(before, dict(after, repeat=3))

    @patch("evals.benchmarks.benchmark_editors.application")
    def test_quota_stops_cloud_run_and_marks_incomplete_data(self, app):
        app.return_value.return_value = dict(echo("Hi"), issue="Gemini quota limit")
        with (TemporaryDirectory() as folder, patch.object(bench, "RUNS", Path(folder)),
              redirect_stdout(io.StringIO()), patch("sys.argv", ["bench", "--editor", "gemini"])):
            self.assertEqual(bench.main(), 1)
            path, = Path(folder).glob("*.json")
            run = json.loads(path.read_text(encoding="utf-8"))
            self.assertTrue(run["partial"])
            app.return_value.assert_called_once()

    @patch("evals.reference.groq_editor.client.preconnect")
    @patch("evals.reference.smart.polish_message", return_value=("OK", ""))
    @patch("evals.benchmarks.benchmark_editors.sleep")
    def test_cloud_gets_raw_input_with_recognition_inside_deadline(self, sleep, edit, connect):
        with patch("evals.benchmarks.benchmark_editors.perf_counter", side_effect=[1.0, 1.32, 1.57]):
            row = bench.application("groq", 320)("Um, OK")
        connect.assert_called_once()
        sleep.assert_called_once_with(.32)
        self.assertEqual(edit.call_args.args, ("Um, OK", "groq"))
        self.assertEqual(edit.call_args.kwargs["stopped"], 1.)
        self.assertEqual((row["edit_ms"], row["stop_ms"]), (250, 570))

    @patch("evals.benchmarks.benchmark_editors.runner_mib", return_value=0)
    @patch("evals.benchmarks.benchmark_editors.application", return_value=echo)
    def test_cli_writes_an_independent_run_and_compares_offline(self, app, _):
        with TemporaryDirectory() as folder, patch.object(bench, "RUNS", Path(folder)), redirect_stdout(io.StringIO()):
            with patch("sys.argv", ["bench"]):
                self.assertEqual(bench.main(), 1)
            path, = Path(folder).glob("*.json")
            run = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(run["editor"], "local")
            self.assertEqual(len(run["rows"]), len(bench.cases("development")))
            with patch("sys.argv", ["bench", "--compare", str(path), str(path)]):
                self.assertEqual(bench.main(), 0)
            app.assert_called_once_with("local", 320)
