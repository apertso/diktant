"""Offline tests for the length study and diagnostic scoring."""

import io
import json
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

from evals.benchmarks import benchmark_lengths as study
from evals.reference.chat_completion import complete
from evals.reference.cloud_keys import CloudError


class LengthStudyTests(unittest.TestCase):
    def test_review_includes_fresh_controls_and_long_messages_in_all_languages(self):
        rows = study.suite("verification")
        previous = {r["input"] for r in study.suite("regression")}
        self.assertTrue(previous.isdisjoint(r["input"] for r in rows))
        for language in ("ru", "en", "mix"):
            for level in range(3):
                group = [r for r in rows if r["id"].startswith(language + "-") and r["level"] == level]
                self.assertEqual({r["input"] == r["expected"] for r in group}, {True, False})
        for name in study.SEEDS:
            cases = study.suite(name)
            self.assertEqual(len({r["id"] for r in cases}), len(cases))
            self.assertEqual(len({r["input"] for r in cases}), len(cases))

    def test_history_does_not_count_review_as_delivered(self):
        rows = [{"id": "test", "input": "A", "expected": "B", "level": 1}]
        with (patch("evals.reference.smart.GroqReview") as pending, patch("evals.reference.smart.polish_message") as polish,
              patch("evals.benchmarks.benchmark_lengths.sleep")):
            polish.return_value = ("A", "Polish timed out")
            pending.return_value.poll.side_effect = [None, ("B", "")]
            result, = study.history_run(rows, 320, 4)
        saved = study.pack(rows[0], result)
        self.assertEqual(saved["outcome"], "timeout")
        self.assertEqual(saved["review_outcome"], "corrected")
        self.assertGreaterEqual(saved["review_ms"], saved["stop_ms"])
        polish.assert_called_once()

    def test_matched_cases_grow_and_include_clean_controls(self):
        rows = study.suite("paired")
        self.assertEqual(len(rows), 72)
        self.assertEqual(len({r["input"] for r in rows}), 72)
        self.assertTrue(all(len(r["input"]) <= 3500 for r in rows))
        sizes = {}
        for level in range(6):
            for language in ("ru", "en", "mix"):
                group = [r for r in rows if r["level"] == level and r["id"].startswith(language + "-")]
                self.assertEqual(len(group), 4)
                self.assertEqual(sum(r["expected"] == r["input"] for r in group), 1)
                for r in group:
                    name = r["id"].rsplit("-", 1)[0]
                    self.assertGreater(len(r["input"].split()), sizes.get(name, 0))
                    sizes[name] = len(r["input"].split())
        self.assertEqual(len(sizes), 12)
        self.assertEqual(len(study.suite("local")), 24)

    def test_dense_has_one_matching_control_per_draft(self):
        rows = study.suite("dense")
        self.assertEqual(len({r["input"] for r in rows}), 12)
        for draft, control in zip(rows[::2], rows[1::2], strict=True):
            self.assertNotEqual(draft["input"], draft["expected"])
            self.assertEqual(draft["expected"], control["input"])
            self.assertEqual(control["input"], control["expected"])

    def test_cutoff_counts_late_fixes_and_rejections_separately(self):
        case = {"input": "A", "expected": "B"}
        reply = {"result": "B", "issue": "", "edit_ms": 619}
        self.assertEqual(study.score(case, reply, 320, 940)["outcome"], "corrected")
        late = study.score(case, reply, 321, 940)
        self.assertEqual((late["outcome"], late["diagnostic"]), ("timeout", "corrected"))
        reply.update(result="A", issue="Rewrite rejected · missing details")
        self.assertEqual(study.score(case, reply, 320, 940)["outcome"], "rejected")
        self.assertEqual(study.score(case, reply, 321, 940)["diagnostic"], "rejected")

    def test_edits_use_original_offsets_and_preserve_metadata(self):
        source = "А и B."
        reply = '{"edits":[["А","Книга"],["B","C"]],"changes":[["B","C"]]}'
        self.assertEqual(json.loads(study.expand_spans(source, reply)),
                         {"text": "Книга и C.", "changes": [["B", "C"]]})
        self.assertEqual(json.loads(study.expand_spans(source, '{"edits":[]}')), {"text": source})

    def test_malformed_missing_ambiguous_or_overlapping_edits_are_rejected(self):
        for edits in [None, ["aa"], [["a", ""]], [["", "x"]], [["z", "x"]], [["aa", "x"]],
                      [["aaab", "x"], ["bc", "y"]], [["bc", "x"], ["aaa", "y"]]]:
            with self.subTest(edits=edits), self.assertRaises(CloudError):
                study.expand_spans("aaabc", json.dumps({"edits": edits}))

    def test_token_recording_only_returns_counts(self):
        conn = Mock()
        response = conn.getresponse.return_value
        response.status = 200
        response.read.return_value = json.dumps({
            "choices": [{"message": {"content": "text"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 90, "completion_tokens": 8, "total_tokens": 98},
        }).encode()
        usage = {}
        self.assertEqual(complete(conn, "groq", "test", "draft", "edit", usage=usage), "text")
        self.assertEqual(usage, {"prompt_tokens": 90, "completion_tokens": 8})
        self.assertEqual(complete(conn, "groq", "test", "draft", "edit"), "text")

    def test_reporting_checks_completeness_without_running_models(self):
        rows = study.suite("dense")
        replies = ({"id": r["id"], "variant": v, "outcome": "timeout", "issue": "timed out",
                    "result": r["input"], "stop_ms": 950} for r in rows for v in study.variants("dense"))
        out = io.StringIO()
        with TemporaryDirectory() as folder, redirect_stdout(out), patch("evals.reference.groq_editor.keys.load") as key:
            path = Path(folder) / "trials.jsonl"
            study.save_run(path, "dense", rows, replies)
            study.report(path)
            self.assertIn("0/12", out.getvalue())
            text = path.read_text(encoding="utf-8")
            path.write_text(text.rsplit("\n", 2)[0] + "\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "missing or repeated"):
                study.report(path)
            key.assert_not_called()
