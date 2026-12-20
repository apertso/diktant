"""Offline tests for the Windows Azure integration. No credentials or network."""

import io
import json
import unittest
import wave
from contextlib import nullcontext
from datetime import datetime
from threading import Event
from time import perf_counter
from unittest.mock import Mock, patch

from desktop import azure_speech as azure
from speech import FRAME_BYTES, RATE
from test_desktop import enabled


class AzureSpeechTests(unittest.TestCase):
    def test_destination_is_always_a_resource(self):
        for value in ("My-Resource", "https://my-resource.services.ai.azure.com/api/projects/demo",
                      "https://my-resource.cognitiveservices.azure.com/"):
            self.assertEqual(azure.resource_name(value), "my-resource")
        for value in ("", "user@example.com", "-invalid", "invalid-", "path/name", "url:80",
                      "https://site.services.ai.azure.com.invalid", "https://site@another.services.ai.azure.com"):
            self.assertEqual(azure.resource_name(value), "")

    def test_sends_whole_recording_only_at_finish(self):
        connected = Event()
        pcm = b"\x04\x00" * RATE
        with patch.object(azure.keys, "load", return_value="test-key"), patch.object(azure, "HTTPSConnection") as https:
            conn = https.return_value
            conn.connect.side_effect = connected.set
            reply = conn.getresponse.return_value
            reply.status = 200
            reply.read.return_value = json.dumps({"combinedPhrases": [{"text": "Merci."}, {"text": "See you!"}]}).encode()
            client = azure.Recognition("my-resource", Event())
            self.assertTrue(connected.wait(2))
            conn.request.assert_not_called()
            self.assertEqual(client.finish(pcm, perf_counter()), ("Merci. See you!", ""))
            https.assert_called_once_with("my-resource.cognitiveservices.azure.com", timeout=3)
            method, path, body, headers = conn.request.call_args.args
            self.assertEqual((method, path), ("POST", azure.PATH))
            self.assertEqual(headers["Ocp-Apim-Subscription-Key"], "test-key")
            self.assertNotIn(b"test-key", body)
            self.assertIn(b'MAI-Transcribe-2.5', body)
            self.assertIn(b'"transcribeStyle": "clean"', body)
            self.assertNotIn(b"locales", body)
            with wave.open(io.BytesIO(body[body.index(b"RIFF"):])) as wav:
                self.assertEqual(wav.getparams()[:3], (1, 2, RATE))
                self.assertEqual(wav.readframes(RATE), pcm)

    def test_cancel_or_expired_never_posts(self):
        for cancel in (True, False):
            with patch.object(azure.keys, "load", return_value="test-key"), patch.object(azure, "HTTPSConnection") as https:
                discard = Event()
                client = azure.Recognition("demo", discard)
                if cancel:
                    discard.set()
                    client.close()
                else:
                    self.assertEqual(client.finish(bytes(640), perf_counter() - 3), ("", "Azure timed out"))
                self.assertTrue(client.done.wait(2))
                https.return_value.request.assert_not_called()

    def test_safe_errors_do_not_include_response_or_credential(self):
        for status, body, expected in ((401, b"private", "Check Azure key or resource"),
                                       (200, b"private", "Azure unavailable"),
                                       (200, b'{"combinedPhrases":[]}', "No Azure transcript")):
            with patch.object(azure.keys, "load", return_value="private"), patch.object(azure, "HTTPSConnection") as https:
                reply = https.return_value.getresponse.return_value
                reply.status = status
                reply.read.return_value = body
                client = azure.Recognition("demo", Event())
                self.assertEqual(client.finish(bytes(640), perf_counter()), ("", expected))

    @unittest.skipUnless(enabled, "Requires requirements-windows.txt")
    def test_record_selects_actual_engine_and_keeps_audio_volatile(self):
        from desktop.engine import Take, record
        from desktop.history import snapshot

        for text, issue in (("Hasta mañana.", ""), ("", "Azure timed out")):
            take = Take(None, "Polished", {}, azure_resource="demo")
            def read(n):
                take.request_stop()
                return bytes(FRAME_BYTES), False
            with (patch("desktop.engine.Session") as local, patch.object(azure, "Recognition") as speech,
                  patch("desktop.engine.polish_message", side_effect=lambda text, **kw: (text, ""))):
                local.return_value.finish.return_value = ("See you.", 0)
                speech.return_value.finish.return_value = (text, issue)
                draft = record(Mock(), take, Mock(), Mock(), Mock(), lambda **kw: nullcontext(Mock(read=read)))
                speech.return_value.finish.assert_called_once_with(bytearray(FRAME_BYTES), take.stopped_at)
                self.assertIsNone(take.audio)
                self.assertEqual(draft.original, text or "See you.")
                row, = snapshot([(datetime.now(), draft)], 1)
                self.assertEqual(row["recognition"], azure.MODEL if text else "GigaAM")
                self.assertEqual(row["gigaam"], None if text else "See you.")
                self.assertEqual(row["recognition_issue"], issue + " · Used GigaAM" if issue else "")
                self.assertEqual(local.return_value.finish.call_count, int(not text))
