"""Groq tests use synthetic messages, mocked keys and no live requests."""

import json
import unittest
from concurrent.futures import Future, wait
from threading import Event
from time import perf_counter
from unittest.mock import patch

import groq_editor
from cloud_keys import CloudError
from smart import GroqReview, check_groq_reply, polish_message


class GroqReviewTests(unittest.TestCase):
    def test_only_matching_list_markers_are_formatting(self):
        for raw, formatted in [
            ("First pack 4 cups, second pack 2 plates and third close the box.",
             "1. Pack 4 cups.\n2. Pack 2 plates.\n3. Close the box."),
            ("Во-первых, купи 4 груши. Во-вторых, испеки 2 пирога.",
             "1. Купи 4 груши.\n2. Испеки 2 пирога."),
        ]:
            self.assertEqual(check_groq_reply(raw, formatted), (formatted, ""))
            for unsafe in (formatted.replace("4", "5"), formatted.replace("2.", "8."),
                           formatted.split("\n", 1)[1], formatted.replace("2 ", "3 ")):
                self.assertEqual(check_groq_reply(raw, unsafe), (raw, "numbers changed"))

    def test_uncertainty_is_visible_to_the_editor_and_still_checked(self):
        for raw, marker, final in [
            ("Maybe reserve 6, no, make that 8 seats.", "Maybe", "Maybe reserve 8 seats."),
            ("Наверное, отложим 6, нет, 8 билетов.", "Наверное", "Наверное, отложим 8 билетов."),
        ]:
            data = json.loads(groq_editor.model_input(raw))
            self.assertEqual(data["keep"], [marker])
            self.assertEqual(data["transcript"], raw)
            self.assertEqual(check_groq_reply(raw, final, [["6", "8"]]), (final, ""))
            self.assertTrue(check_groq_reply(raw, final.replace(marker, ""), [["6", "8"]])[1])

    def test_shorter_question_must_keep_scope_and_polarity(self):
        source = ("Could you see if all these, all the photos in the album? And. "
                  "Check whether they were scanned correctly or not.")
        edit = "Could you check whether all photos in the album were scanned correctly?"
        self.assertEqual(check_groq_reply(source, edit), (edit, ""))
        for unsafe in (edit.replace("all ", ""), edit.replace("were ", "were not "),
                       edit.replace("whether ", ""), edit[:-1] + "."):
            result, reason = check_groq_reply(source, unsafe)
            self.assertTrue(reason)
            self.assertEqual(result, source)

    def test_optional_alternative_does_not_cancel_a_real_negative(self):
        for source, edit, marker in [
            ("Ask if they did not receive the parcel or not.", "Ask whether they did not receive the parcel.", "not "),
            ("Проверь, не истёк ли срок или нет.", "Проверь, не истёк ли срок.", "не "),
        ]:
            self.assertEqual(check_groq_reply(source, edit), (edit, ""))
            self.assertEqual(check_groq_reply(source, edit.replace(marker, "")), (source, "negation changed"))

    def test_only_a_supported_retracted_phrase_can_disappear_from_mixed_speech(self):
        source = "Переключи режим на Warm Light, нет, на Cool White после заката."
        result = "Переключи режим на Cool White после заката."
        pair = [["Warm Light", "Cool White"]]
        self.assertEqual(check_groq_reply(source, result, pair), (result, ""))
        for raw, candidate, changes in [
            (source, result, []),
            (source, result, [["Warm", "Cool White"]]),
            (source, result.replace("после заката", ""), pair),
            (source, result.replace("режим", "таймер"), pair),
            (source.replace("нет,", "или"), result, pair),
            (source.replace(", нет,", "и"), result, pair),
            (source.replace("нет,", "затем"), result, pair),
            (source.replace("нет,", "нет, сохрани PDF,"), result, pair),
            ("Оставь UI. " + source, result, pair),
            ("«" + source + "»", "«" + result + "»", pair),
            (source.replace("Warm Light", "React"), result, [["React", "Cool White"]]),
        ]:
            with self.subTest(raw=raw, candidate=candidate, changes=changes):
                self.assertTrue(check_groq_reply(raw, candidate, changes)[1])

    def test_replacement_metadata_does_not_authorize_rewriting_a_quotation(self):
        for left, right in [('“', '”'), ('«', '»'), ('"', '"')]:
            source = f'The card says {left}Pick 4, no, make that 6{right}.'
            altered = f'The card says {left}Pick 6{right}.'
            self.assertEqual(check_groq_reply(source, altered, [["4", "6"]]),
                             (source, "quotation changed"))
            self.assertEqual(check_groq_reply(source, source), (source, ""))
        raw = 'В афише написано «Начало в 9». Мы мы успеем?'
        edited = 'В афише написано «Начало в 9». Мы успеем?'
        self.assertEqual(check_groq_reply(raw, edited), (edited, ""))

    def test_original_reaches_editor_even_for_explicit_reversals(self):
        raw = ("Please ask Amy to email the form to Ben. "
               "Actually, I mean ask Ben to email the form to Amy after lunch.")
        final = "Please ask Ben to email the form to Amy after lunch."
        self.assertEqual(json.loads(groq_editor.model_input(raw))["transcript"], raw)
        for variant in (raw.replace("to Ben.", "to Ben tomorrow."),
                        raw.replace("the form to Amy", "the file to Amy"),
                        raw.replace("Ben to email", "Liz to email"),
                        raw.replace("Actually, I mean", "Also,")):
            self.assertEqual(json.loads(groq_editor.model_input(variant))["transcript"], variant)
        self.assertTrue(check_groq_reply(final, final.replace("to Amy", "to Liz"))[1])
        self.assertTrue(check_groq_reply(final, final.replace("ask Ben", "ask Liz"))[1])

    def test_adjacent_duplicate_questions_require_an_intact_followup(self):
        draft = "Can you check the notes? Could you check the notes? Only check the spelling."
        merged = "Can you check the notes? Only check the spelling."
        self.assertEqual(check_groq_reply(draft, merged), (merged, ""))
        self.assertTrue(check_groq_reply(draft, merged.replace("spelling", "formatting"))[1])
        self.assertTrue(check_groq_reply(draft.replace("notes? Only", "notes again? Only"), merged)[1])

    def test_repeated_question_must_keep_details_and_conditions(self):
        repeated = ("Could you check what other fields we can import? I can help with that. "
                    "So can you check which extra fields we could bring in?")
        self.assertEqual(json.loads(groq_editor.model_input(repeated))["transcript"], repeated)
        for raw in (repeated.replace("bring in?", "bring in tomorrow?"),
                    repeated.replace("we could", "you could"),
                    "Can you check the file? Can you check the file again?",
                    "Can you check tickets? Can you check bookings?"):
            self.assertEqual(json.loads(groq_editor.model_input(raw))["transcript"], raw)
        draft = "Can you review the report? I mean the report for Erin. Can you review the report by Tuesday?"
        merged = "Can you review the report for Erin by Tuesday?"
        self.assertEqual(check_groq_reply(draft, merged), (merged, ""))
        for unsafe in (merged.replace(" by Tuesday", ""), merged.replace("Erin", "Peter"),
                       merged.replace("Can you", "I will"), merged.replace("Tuesday", "Friday")):
            self.assertTrue(check_groq_reply(draft, unsafe)[1])

    def test_revisions_keep_unrelated_details_and_the_last_value(self):
        raw = "Привет, Вера, ты сможешь в 2 часа сегодня пойти? За кофе? Не, вообще лучше давай в 3:30 на станцию."
        edited = "Привет, Вера! Ты сможешь сегодня в 3:30 пойти на станцию за кофе?"
        changes = [["2 часа", "3:30"]]
        self.assertEqual(check_groq_reply(raw, edited, changes), (edited, ""))
        for bad in ("за кофе", "Вера", "сегодня", "3:30", "на станцию", "?"):
            self.assertTrue(check_groq_reply(raw, edited.replace(bad, ""), changes)[1])
        self.assertTrue(check_groq_reply(raw, edited)[1])
        raw = "For room 7, order 15 folders, sorry, make that 18, and 2 labels."
        edited = "For room 7, order 18 folders and 2 labels."
        self.assertEqual(check_groq_reply(raw, edited, [["15", "18"]]), (edited, ""))
        for bad in (edited.replace("7", "9"), edited.replace("18", "15"), edited.replace("2", "3")):
            self.assertTrue(check_groq_reply(raw, bad, [["15", "18"]])[1])

    def test_literal_corrections_must_come_from_the_transcript(self):
        raw = "Send the notes on Monday, sorry, I meant Wednesday, before lunch."
        edited = "Send the notes on Wednesday before lunch."
        changes = [["Monday", "Wednesday"]]
        self.assertEqual(check_groq_reply(raw, edited, changes), (edited, ""))
        for bad in (edited.replace("Wednesday", "Friday"), edited.replace(" before lunch", "")):
            self.assertTrue(check_groq_reply(raw, bad, changes)[1])
        self.assertTrue(check_groq_reply(raw.replace("sorry, I meant", "or"), edited, changes)[1])
        self.assertTrue(check_groq_reply(raw, edited, [["Monday", "Friday"]])[1])

    def test_correction_metadata_cannot_override_the_source(self):
        for raw, bad, changes in [
            ("Can you come at 6 or 7?", "Can you come at 7?", [["6", "7"]]),
            ("Нужно 5 или 8 копий?", "Нужно 8 копий?", [["5", "8"]]),
            ("Send 5 copies.", "Send 9 copies.", [["5", "9"]]),
            ("Send 5 copies, sorry, 9.", "Send 9 copies.", [["9", "5"]]),
            ("Don't order 6, I mean 9 items.", "Order 9 items.", [["6", "9"]]),
            ("Wait until 6 pm. Actually, 7:30.", "Wait until 7:30 am.", [["6", "7:30"]]),
        ]:
            with self.subTest(raw=raw):
                self.assertTrue(check_groq_reply(raw, bad, changes)[1])

    def test_phonetic_repairs_and_genuine_language_switches(self):
        raw = "Can we wait at 4:30 pm от зе стейшен."
        edited = "Can we wait at 4:30 pm at the station?"
        self.assertEqual(check_groq_reply(raw, edited, phonetic=["от зе стейшен"]), (edited, ""))
        for phonetic in ([], ["unspoken"], [raw]):
            self.assertTrue(check_groq_reply(raw, edited, phonetic=phonetic)[1])
        raw = "Our home page Из Freezing."
        edited = "Our home page is freezing."
        self.assertEqual(check_groq_reply(raw, edited, phonetic=["из", "Из"]), (edited, ""))
        self.assertTrue(check_groq_reply(raw, edited, phonetic=["Из Freezing"])[1])
        raw = "Скажи Лене, что the build is ready."
        self.assertTrue(check_groq_reply(raw, "Скажи Лене, что сборка готова.")[1])

    def test_allow_agreement_only_when_english_terms_survive(self):
        for raw, fixed in [
            ("The upload keep failing.", "The upload keeps failing."),
            ("Передай Кате. We was ready.", "Передай Кате. We were ready."),
            ("У нас проблема. They needs help.", "У нас проблема. They need help."),
            ("Скажи им. I has replied.", "Скажи им. I have replied."),
            ("The reports page take a long time to load.", "The reports page takes a long time to load."),
            ("У нас проблема. I think it need work.", "У нас проблема. I think it needs work."),
            ("Проверь, пожалуйста. It make sense.", "Проверь, пожалуйста. It makes sense."),
        ]:
            self.assertEqual(check_groq_reply(raw, fixed), (fixed, ""))
        for raw, unsafe in [
            ("They need both files.", "They need both file."),
            ("The pages take a long time.", "The pages takes a long time."),
            ("It needs work.", "It need work."),
            ("Проверь это. I think it need work.", "Проверь это. I think it needs help."),
            ("I think it needs both reports.", "I think it needs both report."),
            ("Проверь design review в Slack.", "Проверь review в Slack."),
            ("Передай Кате. We was ready.", "We were ready."),
            ("Передай Кате. We was ready.", "Передай Кате. We are ready."),
            ("Скажи им. I have replied.", "Скажи им. I has replied."),
            ("Ответь им. We were ready.", "Ответь им. We was ready."),
            ("Use React on the backend.", "Use React on the front end."),
            ("Use React.", "Use React on the frontend."),
            ("Please check 4 drafts.", "Please check 5 drafts."),
            ("Please check the logs.", "I will check the logs."),
            ("Are you coming? Where shall we meet?", "Are you coming to the meeting?"),
            ("Пока не отправляй отчёт.", "Отправляй отчёт."),
        ]:
            with self.subTest(raw=raw):
                self.assertTrue(check_groq_reply(raw, unsafe)[1])


class GroqRuntimeTests(unittest.TestCase):
    def setUp(self):
        self.client = groq_editor.GroqClient()
        self.enterContext(patch("groq_editor.client", self.client))
        self.key = self.enterContext(patch.object(groq_editor.keys, "load", return_value="fake-key"))
        self.connect = self.enterContext(patch("groq_editor.HTTPSConnection"))
        self.ready = self.enterContext(patch("groq_editor.select", return_value=([], [], [])))
        self.gemini = self.enterContext(patch("gemini.rewrite"))
        self.local = self.enterContext(patch("smart.polish"))
        self.conn = self.connect.return_value
        self.response = self.conn.getresponse.return_value
        self.response.status = 200
        self.draft = "Can you check the notes?"
        self.reply(self.draft)

    def tearDown(self):
        self.gemini.assert_not_called()
        self.local.assert_not_called()

    def reply(self, text):
        self.response.read.return_value = json.dumps({
            "choices": [{"message": {"content": json.dumps({"text": text})}, "finish_reason": "stop"}],
        }).encode()

    def test_shared_socket_has_no_history_and_no_reasoning(self):
        for draft in (self.draft, "Подтверди время.\n\nЖду ответа."):
            self.reply(draft)
            self.assertEqual(polish_message(draft, "groq"), (draft, ""))
            method, path, body, headers = self.conn.request.call_args.args
            data = json.loads(body)
            self.assertEqual((method, path), ("POST", "/openai/v1/chat/completions"))
            self.assertEqual(headers["Authorization"], "Bearer fake-key")
            self.assertNotIn(b"fake-key", body)
            self.assertEqual(data["model"], "qwen/qwen3.8-27b")
            self.assertEqual(data["reasoning_effort"], "none")
            self.assertEqual(len(data["messages"]), 2)
            message = data["messages"][1]
            self.assertEqual(message["role"], "user")
            self.assertEqual(json.loads(message["content"])["transcript"], draft)
        self.assertEqual(self.connect.call_args.args[0], "api.groq.com")
        self.connect.assert_called_once()
        self.assertEqual(self.conn.request.call_count, 2)
        self.ready.return_value = ([self.conn.sock], [], [])
        self.reply(self.draft)
        self.assertEqual(polish_message(self.draft, "groq"), (self.draft, ""))
        self.assertEqual(self.connect.call_count, 2)

    def test_invalid_reply_never_reaches_clipboard(self):
        for malformed in ("plain text", "null", "[]", '{}', '{"text":5}', '{"text":"x","changes":["5"]}',
                          '{"text":"x","phonetic":3}', '{"text":"x","changes":[["3", 5]]}'):
            with self.subTest(malformed=malformed), patch.object(self.client, "rewrite", return_value=malformed):
                self.assertEqual(polish_message(self.draft, "groq"), (self.draft, "Invalid Groq reply"))

    def test_no_semantic_cleanup_before_or_after_model(self):
        raw = "Um, can you check the tracker? Can you check the tracker?"
        self.reply(raw)
        with patch("smart.clean", side_effect=AssertionError), patch("editing.resolve_corrections", side_effect=AssertionError):
            self.assertEqual(polish_message(raw, "groq"), (raw, ""))
        data = json.loads(self.conn.request.call_args.args[2])
        views = json.loads(data["messages"][1]["content"])
        self.assertEqual(views["transcript"], raw)
        self.assertEqual(views["speech"], "um can you check the tracker can you check the tracker")

    def test_slow_recognizer_consumes_budget_before_cloud(self):
        text, note = polish_message(self.draft, "groq", stopped=perf_counter() - 1.01)
        self.assertEqual((text, note), (self.draft, "Polish timed out"))
        self.key.assert_not_called()
        self.connect.assert_not_called()

    def test_terminal_shows_full_stop_time_separately_from_edit_time(self):
        from contextlib import redirect_stdout
        from io import StringIO

        import diktant

        stopped = perf_counter()
        times = [stopped + 0.25, stopped + 0.60]
        with patch("diktant.perf_counter", side_effect=times), redirect_stdout(StringIO()) as out:
            diktant.show_polished(self.draft, "groq", stopped=stopped)
        self.assertIn("edit 0.350 s  |  after Stop 0.600 s  within 1 s", out.getvalue())
        self.assertNotIn("fake-key", out.getvalue())

    def test_cancel_during_handshake_sends_nothing(self):
        discard = Event()
        self.conn.connect.side_effect = discard.set
        self.assertEqual(polish_message(self.draft, "groq", discard=discard), (self.draft, "Cancelled"))
        self.conn.request.assert_not_called()

    def test_handshake_during_recognition_never_sends_a_draft_or_key(self):
        stopped = perf_counter()
        self.client.preconnect(stopped, Event())
        self.client.opening.join(timeout=1)
        self.conn.connect.assert_called_once()
        self.conn.request.assert_not_called()
        self.assertEqual(polish_message(self.draft, "groq", stopped=stopped), (self.draft, ""))
        self.conn.connect.assert_called_once()
        self.conn.request.assert_called_once()

    def test_preconnect_skips_expired_discarded_and_missing_key_takes(self):
        discard = Event()
        discard.set()
        self.client.preconnect(perf_counter(), discard)
        self.client.preconnect(perf_counter() - 2, Event())
        self.key.assert_not_called()
        self.key.side_effect = CloudError("Groq key missing")
        self.client.preconnect(perf_counter(), Event())
        self.client.opening.join(timeout=1)
        self.connect.assert_not_called()

    def test_slow_handshake_cannot_extend_the_stop_deadline(self):
        release, closed = Event(), Event()
        self.conn.connect.side_effect = lambda: release.wait(2)
        self.conn.close.side_effect = closed.set
        try:
            start = perf_counter()
            stopped = start - 0.79
            self.client.preconnect(stopped, Event())
            text, note = polish_message(self.draft, "groq", stopped=stopped)
            self.assertLess(perf_counter() - start, 0.45)
            self.assertEqual((text, note), (self.draft, "Polish timed out"))
        finally:
            release.set()
        self.assertTrue(closed.wait(1))
        self.conn.request.assert_not_called()

    def test_no_retry_after_rejection_missing_key_or_failure(self):
        self.key.side_effect = CloudError("Groq key missing")
        self.assertEqual(polish_message(self.draft, "groq"), (self.draft, "Groq key missing"))
        self.connect.assert_not_called()
        self.key.side_effect = None
        self.reply("I checked the notes.")
        self.assertIn("rejected", polish_message(self.draft, "groq")[1])
        self.conn.request.assert_called_once()
        for status in (401, 403, 429, 503):
            self.response.status = status
            result, reason = polish_message(self.draft, "groq")
            self.assertEqual(result, self.draft)
            self.assertIn("Groq", reason)
        self.assertEqual(self.conn.request.call_count, 5)

    def test_stalled_edit_does_not_block_finish_or_start_another_request(self):
        release, closed = Event(), Event()
        self.conn.getresponse.side_effect = lambda: (release.wait(2), self.response)[1]
        self.conn.close.side_effect = closed.set
        try:
            start = perf_counter()
            text, note = polish_message(self.draft, "groq", stopped=start - 0.80)
            self.assertLess(perf_counter() - start, 0.45)
            self.assertEqual((text, note), (self.draft, "Polish timed out"))
            self.assertEqual(polish_message(self.draft, "groq"), (self.draft, "Groq busy"))
            self.conn.request.assert_called_once()
        finally:
            release.set()
        self.assertTrue(closed.wait(1))

    def test_late_review_reuses_one_request_and_leaves_next_take_free(self):
        release = Event()
        self.addCleanup(release.set)
        raw = "Both curtains is open."
        fixed = "Both curtains are open."
        self.reply(fixed)
        self.conn.getresponse.side_effect = lambda: (release.wait(2), self.response)[1]
        start = perf_counter()
        stopped = start - 0.78
        review = GroqReview(stopped)
        text, note = polish_message(raw, "groq", stopped=stopped, review=review)
        self.assertLess(perf_counter() - start, 0.5)
        self.assertEqual((text, note), (raw, "Polish timed out"))
        self.assertIsNone(review.poll())
        second = GroqReview(perf_counter())
        self.assertIsNot(review.client, second.client)
        with patch.object(second.client, "rewrite", return_value=json.dumps({"text": self.draft})):
            self.assertEqual(polish_message(self.draft, "groq", review=second), (self.draft, ""))
        self.assertIsNone(second.job)
        release.set()
        review.job.result(timeout=1)
        self.assertEqual(review.poll(), (fixed, ""))
        self.conn.request.assert_called_once()

    def test_late_unsafe_edits_and_expired_or_discarded_reviews_are_never_suggestions(self):
        raw = "Нам нужно 8 ламп."
        for action in ("reject", "expire", "cancel", "failure"):
            release = Event()
            self.addCleanup(release.set)
            self.reply("Нам нужно 9 ламп.")
            self.response.status = 503 if action == "failure" else 200
            self.conn.getresponse.side_effect = lambda event=release: (event.wait(2), self.response)[1]
            stopped = perf_counter() - 0.83
            review = GroqReview(stopped)
            with self.subTest(action=action):
                self.assertEqual(polish_message(raw, "groq", stopped=stopped, review=review)[0], raw)
                if action == "expire":
                    review.deadline = perf_counter() - 1
                    self.assertEqual(review.poll(), ("", "Groq timed out"))
                if action == "cancel":
                    review.abort.set()
                release.set()
                self.assertFalse(wait([review.job], timeout=1).not_done)
                text, issue = review.poll()
                self.assertIn(text, (raw, ""))
                self.assertTrue(issue)
                if action == "reject":
                    self.assertIn("numbers changed", issue)
        self.assertEqual(self.conn.request.call_count, 4)

    def test_review_never_starts_an_expired_request(self):
        stopped = perf_counter() - 1
        review = GroqReview(stopped)
        self.assertEqual(polish_message(self.draft, "groq", stopped=stopped, review=review),
                         (self.draft, "Polish timed out"))
        self.assertIsNone(review.job)
        self.conn.request.assert_not_called()

    def test_cancelled_before_worker_start_has_no_late_suggestion(self):
        review = GroqReview(perf_counter())
        review.job = Future()
        review.job.cancel()
        self.assertEqual(review.poll(), ("", "Cancelled"))
        self.conn.request.assert_not_called()
