import io
import json
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from evals.benchmarks.benchmark_asr import load_reviews, review_pending, score, score_report, summary


class RecognitionScoreTests(unittest.TestCase):
    def test_exact_and_missing_transcripts(self):
        for reference in ("Save the diagram.", "Открой окно."):
            self.assertEqual(score("audio", reference, reference, {})["meaning"], "preserved")
            self.assertEqual(score("audio", reference, "", {})["meaning"], "changed")
        with self.assertRaises(ValueError):
            score("audio", "", "", {})

    def test_word_matches_cannot_decide_meaning(self):
        for source, output in [("No, more tests.", "No more tests."),
                               ("Казнить нельзя, помиловать.", "Казнить, нельзя помиловать."),
                               ("Cool to -5 degrees.", "Cool to 5 degrees.")]:
            result = score("audio", source, output, {})
            self.assertEqual(result["raw_errors"], 0)
            self.assertEqual(result["meaning"], "pending")
            self.assertIn("0 changed, 0 unclear, 1 pending", summary([result]))

    def test_review_is_shared_across_models_and_bound_to_audio_and_both_texts(self):
        with TemporaryDirectory() as tmp:
            p = Path(tmp)
            (p / "01.wav").write_bytes(b"recording")
            ref, text = "Set the gain to ten decibels.", "Set, uh, the gain to 10 dB."
            (p / "01.txt").write_text(ref, encoding="utf-8")
            digest = sha256(b"recording").hexdigest()
            paths = [p / "local.json", p / "cloud.json"]
            for path, field in zip(paths, ("gigaam", "text")):
                row = dict(clip="01.wav", sha256=digest, reference=ref, **{field: text})
                path.write_text(json.dumps([row]), encoding="utf-8")
            with patch("sys.stdout", new_callable=io.StringIO), patch(
                "builtins.input", side_effect=["p", "Same gain and unit."]
            ) as answer:
                review_pending(p, [score_report(path) for path in paths])
                self.assertEqual(answer.call_count, 2)
            for path in paths:
                result, = score_report(path)
                self.assertEqual(result["meaning"], "preserved")
                self.assertGreater(result["raw_errors"], 0)
                self.assertEqual(result["text"], text)
            reviews = load_reviews(p)
            self.assertEqual(score(digest, ref, text.replace("10", "20"), reviews)["meaning"], "pending")
            self.assertEqual(score(digest, ref + " Today.", text, reviews)["meaning"], "pending")
            self.assertEqual(score("other", ref, text, reviews)["meaning"], "pending")
            (p / "01.wav").write_bytes(b"replacement")
            with self.assertRaisesRegex(ValueError, "outdated"):
                score_report(paths[0])

    def test_unknown_cases_are_separate_from_failures(self):
        ref = "Закажи две коробки."
        reviews = {
            ("a", ref, "Закажи 2 коробки."): ("preserved", "Same quantity."),
            ("a", ref, "Не заказывай две коробки."): ("changed", "Negated."),
            ("a", ref, "Закажи... две?"): ("unclear", "Incomplete."),
        }
        rows = [score(*key, reviews) for key in reviews] + [score("a", ref, "Закажи их.", reviews)]
        self.assertIn("1 preserved, 1 changed, 1 unclear, 1 pending", summary(rows))
