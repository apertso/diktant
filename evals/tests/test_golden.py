"""Fast checks for the fixture set and benchmark. No microphone or model."""

import io
import json
import unittest
import wave
from contextlib import redirect_stdout
from unittest.mock import Mock, call, patch

from evals import golden
from evals.benchmarks import benchmark_cloud
from evals.reference import speech
from evals.reference.editing import clean
from evals.reference.smart import safe_edit


class GoldenTests(unittest.TestCase):
    def test_text_fixtures(self):
        for key, source, expected in golden.cases("text"):
            with self.subTest(case=key):
                self.assertEqual(clean(source), expected)

    def test_guard_fixtures(self):
        for key, source, candidate, accept in golden.cases("guards"):
            with self.subTest(case=key):
                self.assertIs(safe_edit(source, candidate), accept)

    def test_audio_inventory(self):
        files = set((golden.DATA / "audio").glob("*.wav"))
        rows = golden.cases("audio")
        self.assertEqual(files, {golden.DATA / "audio" / (r["id"] + ".wav") for r in rows})
        for path in files:
            with self.subTest(clip=path.name), wave.open(str(path), "rb") as wav:
                self.assertEqual((wav.getframerate(), wav.getnchannels(), wav.getsampwidth()), (16000, 1, 2))
                self.assertGreater(wav.getnframes(), 0)

    def replay_clip(self, runner):
        clip = next(row for row in golden.cases("audio") if row["id"] == "en-question")
        self.enterContext(patch.object(runner, "cases", return_value=[clip]))
        model = self.enterContext(patch.object(speech, "load_asr")).return_value
        model.recognize.return_value = clip["spoken"]
        self.enterContext(redirect_stdout(io.StringIO()))
        return clip

    def test_audio_replay_with_reference_recognizer(self):
        self.replay_clip(golden)
        with patch.object(speech, "sleep") as sleep:
            self.assertEqual(golden.check_audio(False), 0)
            sleep.assert_not_called()

    def test_cloud_preparation_replays_locally_at_capture_speed(self):
        clip = self.replay_clip(benchmark_cloud)
        with (patch.object(benchmark_cloud, "OUT"), patch.object(benchmark_cloud, "TIMINGS"),
              patch.object(speech, "sleep") as sleep):
            result = benchmark_cloud.prepare()
            sleep.assert_called()
            self.assertEqual(result[clip["id"]]["draft"], clip["expected"])

    def test_matching(self):
        self.assertEqual(golden.errors("я иду домой".split(), "иду на работу".split()), 3)
        self.assertEqual(golden.errors([], ["extra"]), 1)
        self.assertEqual(golden.errors(["missing"], []), 1)
        self.assertTrue(golden.matches("Проверим React, Node.js?", "проверим react node js?"))
        self.assertFalse(golden.matches("В 7 или в 9?", "В 9?"))
        self.assertFalse(golden.matches("Успеешь?", "Успеешь."))
        self.assertFalse(golden.matches("Hi.\n\nMeet tomorrow.", "Hi. Meet tomorrow."))
        self.assertFalse(golden.matches("1. One\n2. Two", "1. One 2. Two"))

    @patch("evals.golden.polish", side_effect=lambda text, _: text)
    def test_echoing_editor_fails_agreement(self, _):
        with redirect_stdout(io.StringIO()):
            self.assertGreater(golden.check_editor(None), 0)

    @patch("evals.reference.smart.polish")
    def test_revision_targets_pass_the_local_checks(self, edit):
        rows = golden.cases("revisions")
        edit.side_effect = [row["expected"] for row in rows]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(golden.check_revisions(), 0)
        self.assertEqual(edit.call_count, len(rows))

    @patch("evals.golden.polish_message")
    def test_revision_fallback_is_not_an_unchanged_reply(self, edit):
        rows = golden.cases("revisions")
        edit.side_effect = [(row["input"], "Polish timed out" if i == 0 else "Rewrite rejected · numbers changed")
                            for i, row in enumerate(rows)]
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(golden.check_revisions(), len(rows))
        self.assertIn(f"0 unchanged  |  {len(rows) - 1} rejected  |  1 timeout", output.getvalue())

    @patch("evals.golden.subprocess.run")
    @patch("evals.golden.check_editor", side_effect=ConnectionRefusedError)
    def test_android_releases_only_its_own_port_on_failure(self, editor, run):
        run.return_value = Mock(returncode=0, stdout="51901\n")
        with self.assertRaises(ConnectionRefusedError):
            golden.check_android()
        editor.assert_called_once_with(51901)
        self.assertEqual(run.call_args_list, [
            call(["adb", "-d", "forward", "tcp:0", "tcp:8080"], capture_output=True, text=True),
            call(["adb", "-d", "forward", "--remove", "tcp:51901"], capture_output=True, text=True),
        ])

    @patch("evals.golden.subprocess.run")
    @patch("evals.golden.check_editor")
    def test_android_missing_device(self, editor, run):
        run.return_value = Mock(returncode=1, stderr="no device")
        with self.assertRaisesRegex(RuntimeError, "no device"):
            golden.check_android()
        editor.assert_not_called()
        run.assert_called_once()

    @patch("evals.golden.HTTPConnection")
    def test_optional_local_server(self, connection):
        response = connection.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"content":"Hello!"}'
        self.assertEqual(golden.llama_completion(18080, "Hi"), "Hello!")
        self.assertEqual(connection.call_args.args, ("127.0.0.1", 18080))
        method, path, body, _ = connection.return_value.request.call_args.args
        self.assertEqual((method, path), ("POST", "/completion"))
        self.assertIn("<transcript>\nHi\n</transcript>", json.loads(body)["prompt"])
        response.read.return_value = b'{"content":"Hello", "stop_type":"limit"}'
        with self.assertRaises(RuntimeError):
            golden.llama_completion(18080, "Hi")
        connection.return_value.close.assert_called()
