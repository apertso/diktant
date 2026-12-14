"""Cloud editing tests must never use real credentials or leave the machine."""

from contextlib import redirect_stdout
from io import StringIO
import json
import os
from threading import Event
from time import perf_counter
import unittest
from unittest.mock import patch

import diktant
import gemini
from smart import polish_message, polish_note, polish_with_gemini


class GeminiTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, GEMINI_API_KEY="test-env-key"))
        self.saved = self.enterContext(patch("gemini.keys.saved_key", return_value=""))
        self.connect = self.enterContext(patch("gemini.HTTPSConnection"))
        self.conn = self.connect.return_value
        self.response = self.conn.getresponse.return_value
        self.response.status = 200
        self.local = self.enterContext(patch("smart.polish", side_effect=lambda text, *a, **kw: text))

    def reply(self, text, reason="STOP"):
        parts = [{"thought": True, "text": "Hidden analysis"}, {"text": text}]
        self.response.read.return_value = json.dumps({
            "candidates": [{"finishReason": reason, "content": {"parts": parts}}]
        }).encode()

    def test_text_only_with_saved_key_and_no_local_edit(self):
        self.saved.return_value = "test-stored-key"
        draft = "Проверь design review в пятницу."
        result = "Пожалуйста, проверь design review в пятницу."
        self.reply(result)
        self.assertEqual(polish_with_gemini(draft), (result, "", ""))
        self.connect.assert_called_once_with("generativelanguage.googleapis.com", timeout=8)
        self.conn.request.assert_called_once()
        method, path, body, headers = self.conn.request.call_args.args
        self.assertEqual(method, "POST")
        self.assertEqual(path, "/v1beta/models/gemini-3.5-flash-lite:generateContent")
        self.assertEqual(headers["x-goog-api-key"], "test-stored-key")
        request = json.loads(body)
        self.assertEqual(set(request), {"contents", "systemInstruction", "generationConfig"})
        self.assertEqual(request["contents"], [{"role": "user", "parts": [{"text": draft}]}])
        self.assertNotIn(b"test-stored-key", body)
        self.conn.close.assert_called_once()
        self.local.assert_not_called()

    def test_terminal_sends_only_cleaned_draft_in_gemini_mode(self):
        self.reply("Could you review the report?")
        with redirect_stdout(StringIO()) as out:
            diktant.show_polished("Um, can you review the report?", None)
            self.saved.assert_not_called()
            self.connect.assert_not_called()
            diktant.show_polished("Um, can you review the report?", "gemini")
        self.conn.request.assert_called_once()
        _, _, body, headers = self.conn.request.call_args.args
        self.assertEqual(headers["x-goog-api-key"], "test-env-key")
        self.assertEqual(json.loads(body)["contents"][0]["parts"], [{"text": "Can you review the report?"}])
        self.assertIn("Could you review the report?", out.getvalue())
        self.assertNotIn("test-env-key", out.getvalue())

    def test_missing_key_and_offline_editor(self):
        os.environ["GEMINI_API_KEY"] = " "
        self.local.side_effect = ConnectionRefusedError()
        result, issue, cloud = polish_with_gemini("Проверим завтра.")
        self.assertEqual(result, "Проверим завтра.")
        self.assertEqual(polish_note(issue, cloud), "Kept draft · Gemini key missing · Editor unavailable")
        self.assertEqual(self.local.call_args.args[1], "gemma")
        self.connect.assert_not_called()

    def test_unsafe_cloud_result_is_never_fed_to_local_model(self):
        draft = "Please check the 2 jobs in Intake marked Needs Verification."
        for unsafe in (draft.replace("2", "3"), draft.replace("Intake", "Review"),
                       draft.replace("Needs Verification", "Declined"), draft.replace("Please", "I will")):
            with self.subTest(unsafe=unsafe):
                self.reply(unsafe)
                result, issue, cloud = polish_with_gemini(draft)
                self.assertEqual((result, issue), (draft, ""))
                self.assertIn("Local polish", polish_note(issue, cloud))
                self.assertIn("rejected", cloud)
                self.assertEqual(self.local.call_args.args, (draft, "gemma"))
        self.assertEqual(self.conn.request.call_count, 4)

    def test_broken_blocked_and_truncated_replies_use_local_editor(self):
        draft = "Please review the invoice."
        self.reply(draft, "MAX_TOKENS")
        for payload in (self.response.read.return_value, b'{"promptFeedback":{"blockReason":"SAFETY"}}',
                        b'{"candidates":[null]}', b'{"candidates":[]}', b"not-json"):
            self.response.read.return_value = payload
            result, issue, cloud = polish_with_gemini(draft)
            self.assertEqual((result, issue), (draft, ""))
            self.assertIn("Gemini", cloud)
        self.assertEqual(self.local.call_count, 5)

    def test_no_retry_redirect_or_raw_error_in_notice(self):
        for status in (302, 400, 403, 429, 503):
            self.response.status = status
            _, issue, cloud = polish_with_gemini("Please review the invoice.")
            self.assertFalse(issue)
            self.assertIn("Gemini", cloud)
        self.assertEqual(self.conn.request.call_count, 5)
        self.response.read.assert_not_called()
        self.conn.connect.side_effect = OSError("test-env-key")
        self.assertEqual(polish_with_gemini("Hello."), ("Hello.", "", "Gemini unavailable"))

    def test_cancel_before_or_during_connect_never_sends_text(self):
        discard = Event()
        discard.set()
        self.assertEqual(polish_with_gemini("Hello.", discard=discard)[1], "Cancelled")
        self.assertEqual(polish_with_gemini("x" * 3501)[1], "Long message")
        self.saved.assert_not_called()
        discard.clear()
        self.conn.connect.side_effect = discard.set
        self.assertEqual(polish_with_gemini("Hello.", discard=discard)[1], "Cancelled")
        self.conn.request.assert_not_called()
        self.local.assert_not_called()

    def test_cloud_deadline_leaves_time_for_local_polish(self):
        release = Event()
        closed = Event()
        self.conn.connect.side_effect = lambda: release.wait(2)
        self.conn.close.side_effect = closed.set
        try:
            start = perf_counter()
            with patch("gemini.TIMEOUT", 0.1):
                self.assertEqual(polish_with_gemini("Hello."), ("Hello.", "", "Gemini timed out"))
            self.assertLess(perf_counter() - start, 1)
            self.local.assert_called_once()
        finally:
            release.set()
        self.assertTrue(closed.wait(1))
        self.conn.request.assert_not_called()

    @patch("cloud_keys.win32cred")
    def test_write_only_valid_key_as_windows_credential(self, storage):
        for invalid in ("", "a b", "a\nb", "тест"):
            with self.assertRaises(gemini.GeminiError):
                gemini.keys.save_key(invalid)
        storage.CredWrite.assert_not_called()
        gemini.keys.save_key(" new-test-key ")
        entry = storage.CredWrite.call_args.args[0]
        self.assertEqual(entry["CredentialBlob"], "new-test-key")
        self.assertEqual(entry["Persist"], storage.CRED_PERSIST_LOCAL_MACHINE)
        gemini.keys.remove_key()
        storage.CredDelete.assert_called_once_with(entry["TargetName"], entry["Type"])

    def test_existing_polished_mode_never_uses_saved_credentials(self):
        self.saved.return_value = "test-stored-key"
        self.assertEqual(polish_message("Hello."), ("Hello.", ""))
        self.saved.assert_not_called()
        self.connect.assert_not_called()
