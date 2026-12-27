"""Use fake replies only. Never read credentials or make network requests."""

import json
import unittest
from unittest.mock import Mock, patch

from evals.benchmarks import benchmark_cloud as bench


class CloudBenchmarkTests(unittest.TestCase):
    def setUp(self):
        self.connect = self.enterContext(patch("evals.benchmarks.benchmark_cloud.HTTPSConnection"))
        self.local = self.enterContext(patch("evals.benchmarks.benchmark_cloud.polish_message"))
        self.enterContext(patch("evals.benchmarks.benchmark_cloud.sleep"))
        self.enterContext(patch("builtins.print"))
        self.row = {"draft": "Please review the 3 files.", "seconds": 0.3}
        self.conn = self.connect.return_value
        self.response = self.conn.getresponse.return_value
        self.response.status = 200
        self.reply(self.row["draft"])

    def reply(self, text, tokens=0, finish="stop"):
        self.response.read.return_value = json.dumps({
            "choices": [{"message": {"content": text}, "finish_reason": finish}],
            "usage": {"completion_tokens_details": {"reasoning_tokens": tokens}},
        }).encode()

    def test_equivalent_non_reasoning_requests(self):
        for name, (host, path, model) in bench.PROVIDERS.items():
            with self.subTest(name=name):
                result = bench.measure({}, name, "synthetic-key", self.row)
                self.connect.assert_called_with(host, timeout=8)
                method, endpoint, body, headers = self.conn.request.call_args.args
                self.assertEqual((method, endpoint), ("POST", path))
                self.assertEqual(headers["Authorization"], "Bearer synthetic-key")
                self.assertNotIn(b"synthetic-key", body)
                payload = json.loads(body)
                self.assertEqual(payload["reasoning_effort"], "none")
                self.assertEqual(payload["model"], model)
                self.assertEqual(payload["messages"][-1]["content"], self.row["draft"])
                self.assertFalse(payload["stream"])
                self.assertTrue(result["reference_match"])
                self.assertFalse(result["rejected"])
        self.local.assert_not_called()

    def test_rejection_includes_local_fallback_and_original_asr_wait(self):
        self.reply("Please review the 9 files.")
        self.local.return_value = (self.row["draft"], "")
        with patch("evals.benchmarks.benchmark_cloud.perf_counter", side_effect=[10, 10.5, 12]):
            result = bench.measure({}, "groq", "test", self.row)
        self.assertEqual(result["rejected"], "numbers changed")
        self.assertEqual(result["stop_to_check_s"], 0.8)
        self.assertEqual(result["stop_to_result_s"], 2.3)
        self.local.assert_called_once_with(self.row["draft"], timeout=19.5)

    def test_reject_reasoning_or_incomplete_reply(self):
        for text, tokens, finish in [("OK", 15, "stop"), ("<think>test", 0, "stop"), ("OK", 0, "length")]:
            self.reply(text, tokens, finish)
            with self.assertRaises(bench.ProviderError):
                bench.request(self.conn, "cerebras", "test", "Hello.")

    def test_timeout_keeps_a_failed_sample_and_closes_connection(self):
        self.conn.getresponse.side_effect = TimeoutError()
        self.local.return_value = (self.row["draft"], "")
        results = bench.benchmark({"groq": "test"}, [("one", self.row)])
        self.assertEqual(results["groq"]["one"]["rejected"], "timeout")
        self.conn.close.assert_called_once()

    def test_http_failure_stops_only_that_provider(self):
        failed = Mock()
        failed.getresponse.return_value.status = 401
        self.connect.side_effect = [failed, self.conn, self.conn]
        rows = bench.benchmark({"groq": "test", "cerebras": "other"}, [("a", self.row), ("b", self.row)])
        self.assertFalse(rows["groq"])
        self.assertEqual(len(rows["cerebras"]), 2)
        failed.request.assert_called_once()
        failed.getresponse.return_value.read.assert_not_called()
        self.local.assert_not_called()
