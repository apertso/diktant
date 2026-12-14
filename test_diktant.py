from contextlib import closing, redirect_stdout
import io
import json
import sys
from threading import Event
from time import perf_counter
import unittest
from unittest.mock import Mock, patch

import diktant
from editing import changed_number, clean, numbers_changed, polish, review_notes, split_instruction
from smart import SmartEditor, needs_edit, polish_message, safe_edit
from speech import FRAME_BYTES, LIMIT, SAMPLES, Session


class EditingTests(unittest.TestCase):
    def test_fillers_and_restarts(self):
        self.assertEqual(clean("Эээ, ну, я хотел, я хотел спросить."), "Я хотел спросить.")
        self.assertEqual(clean("Um, I, I think it's very, very useful."), "I think it's very, very useful.")

    def test_corrections(self):
        self.assertEqual(clean("В пятницу. Ой, нет, во вторник в 12:30."), "Во вторник в 12:30.")
        self.assertEqual(clean("Давай в 15:30, точнее, в 16:00."), "Давай в 16:00.")
        self.assertEqual(clean("В пятницу и в субботу."), "В пятницу и в субботу.")

    def test_numeric_retraction(self):
        source = "Предлагаю в 6 вечера встретиться. А, хотя нет, я в 6 не смогу, давай в 8 лучше."
        expected = "Предлагаю в 8 вечера встретиться."
        self.assertEqual(clean(source), expected)
        self.assertFalse(numbers_changed(source, expected))
        self.assertTrue(numbers_changed(source, "Предлагаю в 6 вечера встретиться."))
        self.assertTrue(numbers_changed(source, "Предлагаю в 10 вечера встретиться."))
        self.assertTrue(numbers_changed("Два платежа 15 700 и 17 700.", "Платёж 17 700."))
        self.assertTrue(numbers_changed("В 7 или в 9?", "В 9?"))
        self.assertEqual(clean("Общий код 17 700 17 700."), "Общий код 17 700 17 700.")

    def test_russian_invitation_accepts_the_final_time_and_location(self):
        samples = [
            ("Привет, Ирина, ты сможешь сегодня в 4 часа пойти за чаем? А вообще нет, давай в 5:15. На площади.",
             "Привет, Ирина! Ты сможешь сегодня в 5:15 пойти за чаем на площади?"),
            ("Вы сможете в 10 часов встретиться? А вообще нет, давайте лучше в 11:30. В офисе.",
             "Вы сможете в 11:30 встретиться в офисе?"),
            ("Встретимся завтра в 14:00? Хотя нет, давай в 15:30 на вокзале.",
             "Встретимся завтра в 15:30 на вокзале?"),
            ("Сможешь встретиться сегодня в 2 часа? Ой, нет, давай в 3:30. У метро.",
             "Сможешь встретиться сегодня в 3:30 у метро?"),
        ]
        for raw, expected in samples:
            with self.subTest(raw=raw):
                self.assertEqual(clean(raw), expected)
                self.assertEqual(clean(expected), expected)
                self.assertTrue(safe_edit(raw, expected))
                self.assertFalse(numbers_changed(raw, expected))
        raw, expected = samples[0]
        for before, after in (("Ирина", "Анна"), ("5:15", "4"), ("5:15", "17:15"), ("сегодня", "завтра"),
                              ("пойти за чаем ", ""), (" на площади", ""), ("на площади", "в кафе"), ("?", ".")):
            self.assertFalse(safe_edit(raw, expected.replace(before, after)))

    def test_russian_invitation_does_not_swallow_real_negations_or_alternatives(self):
        for original in (
            "Ты сможешь сегодня в 2 или в 3? А вообще нет, давай в 4:30.",
            "Ты сможешь сегодня в 2 часа прийти? Нет, не смогу.",
            "Сможешь в 2 раза ускорить загрузку? А вообще нет, давай в 3:30.",
            "Сможешь сегодня в 2 часа подойти? А вообще нет, давай в 3:75.",
            "Сможешь сегодня в 2 часа дня подойти? А вообще нет, давай в 3:30.",
            "Сможешь сегодня в 2 часа прийти? А вообще нет, давай в 3:30. На станции ремонт.",
        ):
            with self.subTest(original=original):
                self.assertEqual(clean(original), original)

    def test_explicit_english_time_retraction(self):
        samples = [
            ("Hey Ellie, are you free for lunch tomorrow at 1 p.m. Actually no make it Make that 1:15 p.m. At the cafe.",
             "Hey Ellie, are you free for lunch tomorrow at 1:15 p.m. at the cafe?"),
            ("Could we meet at 9 a.m.? Sorry, make that 11:30 a.m. Near the museum.",
             "Could we meet at 11:30 a.m. near the museum?"),
            ("Can we meet at 09:00? Make it 12:45.", "Can we meet at 12:45?"),
            ("Are you available at 11 AM? No, make that 12:30 PM.", "Are you available at 12:30 PM?"),
            ("Please meet at gate 4 at 4 p.m. Actually, make it 5:15 p.m. Don't change gate 4.",
             "Please meet at gate 4 at 5:15 p.m. Don't change gate 4."),
        ]
        for raw, expected in samples:
            with self.subTest(raw=raw):
                self.assertEqual(clean(raw), expected)
                self.assertEqual(clean(expected), expected)
                self.assertFalse(numbers_changed(raw, expected))
                self.assertTrue(safe_edit(raw, expected))

    def test_implicit_am_pm_after_spoken_time_correction(self):
        samples = [
            ("Ha! Hey Liz, are you free for tea tomorrow at 1 pm? Actually no make the 2:30. At the park.",
             "Hey Liz, are you free for tea tomorrow at 2:30 p.m. at the park?"),
            ("Can we meet at 9 a.m.? Sorry, make it 10:15 at the office.",
             "Can we meet at 10:15 a.m. at the office?"),
            ("Can we meet at 12 pm? No, make that 1:15. От зе стейшен.",
             "Can we meet at 1:15 p.m. at the station?"),
            ("Could we meet at 2 PM? Actually, no, make the 3:15 a.m. at the hotel.",
             "Could we meet at 3:15 a.m. at the hotel?"),
            ("Are you free at 2 pm? Actually, no, make the 3:45. От зе стейшен.",
             "Are you free at 3:45 p.m. at the station?"),
        ]
        for raw, expected in samples:
            with self.subTest(raw=raw):
                self.assertEqual(clean(raw), expected)
                self.assertEqual(clean(expected), expected)
                self.assertTrue(safe_edit(raw, expected))
                self.assertFalse(numbers_changed(raw, expected))
        raw, expected = samples[0]
        for unsafe in (expected.replace("2:30", "1"), expected.replace("p.m.", "a.m."),
                       expected.replace(" at the park", "")):
            self.assertFalse(safe_edit(raw, unsafe))

    def test_preserve_ambiguous_rescheduling_and_unrelated_exclamations(self):
        for original in (
            "Can we meet at 2 pm? Actually no make the 3:30 train.",
            "Could we meet at 2 pm? Make the 3:30.",
            "Can we meet at 2 pm? Actually no make the 3 tickets.",
            "Are you free at 11 am? Actually, make it 12:30.",
            "Can we meet at 11 pm? No, make that 1:30.",
            "Can we meet at 2 pm or 3:30?",
            "Ha! Hey Ann, I loved that joke.",
        ):
            with self.subTest(original=original):
                self.assertEqual(clean(original), original)

    def test_station_after_english_meeting_time(self):
        samples = [
            ("Hey Ellen, are you free for tea tomorrow at 4:30 pm от зе стейшен.",
             "Hey Ellen, are you free for tea tomorrow at 4:30 p.m. at the station?"),
            ("Could we meet at 9am? От зэ стэйшн.",
             "Could we meet at 9 a.m. at the station?"),
            ("Can we meet at 1 p.m. Actually no make it Make that 2:30 p.m. Ат зе стейшн.",
             "Can we meet at 2:30 p.m. at the station?"),
            ("Я уже в пути. Are you available at 4 pm at the стейшен?",
             "Я уже в пути. Are you available at 4 p.m. at the station?"),
        ]
        for raw, expected in samples:
            with self.subTest(raw=raw):
                self.assertEqual(clean(raw), expected)
                self.assertEqual(clean(expected), expected)
                self.assertTrue(safe_edit(raw, expected))
                self.assertFalse(safe_edit(expected, expected.replace(" at the station", "")))
                self.assertFalse(safe_edit(expected, expected.replace("station", "airport")))

    def test_preserve_russian_locations_and_quoted_phonetics(self):
        self.assertEqual(clean("Can we meet at 4 pm near the museum?"), "Can we meet at 4 p.m. near the museum?")
        for text in (
            "Can we meet at 4 pm у станции?",
            "Let's leave at 2 pm от станции до парка.",
            "Это фраза «от зе стейшен».",
            "Сообщение от Зе Стейшен.",
            "We leave at 4 pm. От станции идти пять минут.",
        ):
            with self.subTest(text=text):
                self.assertEqual(clean(text), text)
        self.assertFalse(safe_edit("Can we meet at 4 pm у станции?", "Can we meet at 4 p.m. at the station?"))
        self.assertFalse(safe_edit("Я уже в пути. Can we meet at 2 pm от зе стейшен?",
                                   "Can we meet at 2 p.m. at the station?"))

    def test_keep_time_options_and_unrelated_numbers(self):
        for draft in (
            "Could we meet at 2 p.m. or at 3:30 p.m.?",
            "We can meet at 2 p.m. and at 3:30 p.m.",
            "The budget is at 200. Actually no make that 300.",
            "Let's meet at 3 p.m. Make it 4 tickets.",
            "We close at 2 p.m. Make that 3:30 p.m. too.",
            "We close at 2 p.m. Make that 14:75.",
            "Are you free at 3:30 p.m. At first I was nervous.",
        ):
            with self.subTest(draft=draft):
                self.assertEqual(clean(draft), draft)
        raw = "Do not move gate 4. We meet at 2 p.m. Actually no make it 3:30 p.m."
        good = "Do not move gate 4. We meet at 3:30 p.m."
        self.assertTrue(safe_edit(raw, good))
        self.assertTrue(safe_edit(raw, good.replace("p.m.", "PM.")))
        for bad in (good.replace("3:30", "2"), good.replace("3:30", "3:45"),
                    good.replace("p.m.", "a.m."), good.replace(" p.m.", "."),
                    good.replace("gate 4", "gate 9"), good.replace("Do not move", "Move")):
            self.assertFalse(safe_edit(raw, bad))
        self.assertFalse(safe_edit("Meet at 2 p.m. or at 3:30 p.m.?", "Meet at 3:30 p.m.?"))

    def test_fragments(self):
        self.assertEqual(clean("It is a bit. Unfinished. We need to to check the. UI UX."),
                         "It is a bit unfinished. We need to check the UI/UX.")
        self.assertEqual(clean("Думаю, но Давай уточним."), "Думаю, но давай уточним.")
        self.assertEqual(clean("We waited for a long time. For a long time, so we left."),
                         "We waited for a long time, so we left.")
        self.assertEqual(clean("We work remotely, so. Distributed teams discuss in in special sessions."),
                         "We work remotely, so distributed teams discuss in special sessions.")
        self.assertEqual(clean("We check in in the morning."), "We check in in the morning.")

    def test_stack_names(self):
        source = "На ангуляре и реакте. Нод джей эс, Скюэл, Постгресс."
        self.assertEqual(clean(source), "На Angular и React. Node.js, SQL, PostgreSQL.")
        for unchanged in ["JAS-экспресс, на джейс.", "Реактор и реакция.", "How will they react?",
                          "Angular, React, Node.js, Express, SQL и PostgreSQL."]:
            self.assertEqual(clean(unchanged), unchanged)
        self.assertTrue(safe_edit("На ангуляре и реакте.", "На Angular и React."))
        self.assertFalse(safe_edit("Стек React на джейс.", "Стек React на JavaScript."))
        self.assertFalse(safe_edit("We use Angular and React.", "We use Angular."))

    def test_ambiguous_console_change(self):
        source = "GTA 6 для Xbox, PS3 и PS5."
        self.assertEqual(changed_number(source, "GTA 6 для Xbox и PS5."), "check PS3")
        self.assertIsNone(changed_number(source, source))
        self.assertFalse(safe_edit(source, "GTA 6 для Xbox и PS5."))
        self.assertTrue(numbers_changed("Два релиза.", "Два релиза в 2027."))

    def test_contractions(self):
        self.assertFalse(review_notes("Проверим I am ready.", "Проверим I'm ready."))
        self.assertFalse(review_notes("Проверим I would like it.", "Проверим I’d like it."))
        self.assertFalse(review_notes("А... The weather looks fine.", "The weather looks fine."))
        self.assertIn("Russian text disappeared", review_notes("Нет. It works.", "It works."))

    @patch("editing.HTTPConnection")
    def test_instruction_separate_from_draft(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"message":{"content":"Hello!"}}'
        with redirect_stdout(io.StringIO()):
            diktant.compare("Hi! Instruction: make it formal.", 0, "lfm3", instruction=True)
        body = json.loads(connect.return_value.request.call_args.args[2])
        self.assertEqual(body["model"], "qwen3:1.7b")
        self.assertEqual(body["messages"][-1]["content"], "make it formal.\n\nHi!")

    @patch("editing.HTTPConnection")
    def test_background_stream(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.__iter__.return_value = [b'{"response":"Hello"}', b'{"response":"!","done":true}']
        self.assertEqual(polish("Hi", "lfm3", cancelled=Event()), "Hello!")
        response.__iter__.return_value = [b'{"response":"unfinished"}']
        with self.assertRaises(RuntimeError):
            polish("Hi", "lfm3", cancelled=Event())
        stop = Event()
        stop.set()
        self.assertEqual(polish("Hi", "lfm3", cancelled=stop), "")

    def test_instruction_split(self):
        self.assertEqual(split_instruction("Привет! Инструкция, сделай короче."),
                         ("Привет!", "сделай короче."))
        self.assertEqual(split_instruction("Hi. Make it more professional."),
                         ("Hi.", "Make it more professional."))
        with self.assertRaises(ValueError):
            split_instruction("Please send the draft to Helen.")

    def test_mixed_and_paragraph(self):
        self.assertEqual(clean("Уточни у Chat GPT. Новый абзац. открой GitHub и Telegram."),
                         "Уточни у ChatGPT.\n\nОткрой GitHub и Telegram.")
        self.assertEqual(clean("Добавь новый абзац в письмо."), "Добавь новый абзац в письмо.")
        self.assertEqual(clean("iOS и macOS."), "iOS и macOS.")

    def test_explicit_enumerations(self):
        self.assertEqual(clean("План. Во-первых, раз. Во-вторых, два. И, в-третьих, три."),
                         "План.\n\n1. Раз.\n2. Два.\n3. Три.")
        self.assertEqual(clean("First, read. Second, write."), "1. Read.\n2. Write.")
        self.assertEqual(clean("Во-первых, рано."), "Во-первых, рано.")

    def test_review(self):
        notes = review_notes("Сделай review до 15:30.", "Проверь до 14:30.")
        self.assertIn("numbers changed", notes)
        self.assertTrue(any("review" in n for n in notes))
        notes = review_notes("Список. Во-первых, раз. Во-вторых, два.", "Список.\n1. Раз.\n2. Два.")
        self.assertNotIn("numbers changed", notes)

    @patch("diktant.polish", return_value="Проверь сумму 17 700 рублей.")
    def test_withhold_numeric_change(self, _):
        output = io.StringIO()
        with redirect_stdout(output):
            diktant.compare("Проверь сумму 15 700 рублей.", 0.1, "lfm3")
        self.assertIn("withheld", output.getvalue())
        self.assertNotIn("17 700", output.getvalue())

    @patch("editing.HTTPConnection")
    def test_local_rewrite_only(self, connect):
        conn = connect.return_value
        response = conn.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"message":{"content":"Hello!"}}'
        self.assertEqual(polish("Well, hello!"), "Hello!")
        self.assertEqual(connect.call_args.args, ("127.0.0.1", 11434))
        request = json.loads(conn.request.call_args.args[2])
        self.assertFalse(request["think"])
        self.assertEqual(request["model"], "qwen3:1.7b")
        response.read.return_value = b'{"message":{"content":"abc"},"done_reason":"length"}'
        with self.assertRaises(RuntimeError):
            polish("Hello!")

    @patch("editing.HTTPConnection")
    def test_spokenly_uses_raw_prompt_and_same_runner_options(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"response":"Hello!"}'
        response.__iter__.return_value = [b'{"response":"Hello!","done":true}']
        for key in ("spokenly", "lfm3"):
            requests = []
            for cancel in (None, Event()):
                self.assertEqual(polish("um hello", key, cancelled=cancel), "Hello!")
                method, endpoint, body, _ = connect.return_value.request.call_args.args
                self.assertEqual((method, endpoint), ("POST", "/api/generate"))
                request = json.loads(body)
                self.assertTrue(request["raw"])
                self.assertEqual(request["stream"], cancel is not None)
                requests.append(request)
            self.assertEqual(requests[0]["options"], requests[1]["options"])
            if key == "spokenly":
                self.assertEqual(request["prompt"], "text: um hello\nout:")
                self.assertEqual(request["model"], "diktant-spokenly:cleanup1")

    @patch("editing.HTTPConnection")
    def test_comparison_editors(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"response":"Hello!", "message":{"content":"Hello!"}}'
        for key, model in [("girgur", "diktant-girgur:2b"), ("granite", "granite4:3b"),
                           ("gemma", "gemma4:e2b")]:
            with self.subTest(key=key):
                self.assertEqual(polish("Hi", key), "Hello!")
                _, endpoint, body, _ = connect.return_value.request.call_args.args
                self.assertEqual(json.loads(body)["model"], model)
                self.assertEqual(endpoint, "/api/generate" if key == "girgur" else "/api/chat")

    @patch("editing.HTTPConnection")
    def test_dictation_models(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"response":"Hello!"}'
        for editor, tag in [("murmur", "0.8b"), ("lfm3", "lfm3")]:
            with self.subTest(editor=editor):
                self.assertEqual(polish("Well, hello!", editor), "Hello!")
                method, endpoint, body, _ = connect.return_value.request.call_args.args
                self.assertEqual((method, endpoint), ("POST", "/api/generate"))
                request = json.loads(body)
                self.assertEqual(request["model"], f"diktant-murmur:{tag}")
                self.assertTrue(request["raw"])
                self.assertFalse(request["think"])
                self.assertIn("<transcript>\nWell, hello!\n</transcript>", request["prompt"])
                self.assertEqual(request["prompt"].startswith("<|startoftext|>"), editor == "lfm3")
        for payload in [b'{"response":""}', b'{"response":"oops","done_reason":"length"}']:
            response.read.return_value = payload
            with self.assertRaises(RuntimeError):
                polish("Hello!", "lfm3")
        with self.assertRaises(KeyError):
            polish("Hello!", "unknown")


class WholeMessageTests(unittest.TestCase):
    @patch("smart.polish")
    def test_quoted_words_must_remain_quoted_in_order(self, edit):
        source = 'The labels say “High tide” and “Low tide”.'
        for reply in ['The labels say "Low tide" and "High tide".',
                      'The labels say High tide and Low tide.']:
            edit.return_value = reply
            self.assertEqual(polish_message(source), (source, "Rewrite rejected · quotation changed"))
        edit.return_value = 'The labels say "High tide" and "Low tide".'
        self.assertEqual(polish_message(source), (edit.return_value, ""))

    @patch("editing.HTTPConnection")
    def test_local_restart_is_an_ollama_edit_and_never_part_of_the_prompt_instructions(self, connect):
        source = "Давай созвонимся в 3, а не давай в 4."
        expected = "Давай созвонимся в 4."
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.__iter__.return_value = [json.dumps({"response": expected, "done": True}).encode()]
        with patch("groq_editor.client.rewrite", side_effect=AssertionError):
            self.assertEqual(polish_message(source), (expected, ""))
        connect.assert_called_once_with("127.0.0.1", 11434, timeout=20)
        body = json.loads(connect.return_value.request.call_args.args[2])
        self.assertEqual(body["model"], "diktant-murmur:lfm3")
        self.assertIn("3", body["prompt"])
        self.assertIn("4", body["prompt"])
        self.assertNotIn("созвонимся", body["prompt"].split("<|im_start|>user")[0])
        self.assertNotIn(expected.casefold(), body["prompt"].casefold())

    @patch("smart.polish")
    def test_self_correction_requires_the_models_own_words(self, edit):
        source = "Давай начнём в 10, а не давай в 11."
        for reply, accepted in [(source, True), ("Давай начнём в 11!", True),
                                ("Давай начнём в 10.", False), ("Давай начнём в 12.", False),
                                ("Давай в 11.", False), ("Давай начнём в 11, а не в 10.", False)]:
            with self.subTest(reply=reply):
                edit.return_value = reply
                result, notice = polish_message(source)
                self.assertEqual(result, reply if accepted else source)
                self.assertEqual(bool(notice), not accepted)
        edit.side_effect = ConnectionRefusedError()
        self.assertEqual(polish_message(source), (source, "Editor unavailable"))

    @patch("smart.polish")
    def test_numeric_revision_retries_original_once_with_punctuation(self, edit):
        source = "Нам нужно 8 тарелок. Хотя нет, 12 для гостей."
        expected = "Нам нужно 12 тарелок для гостей."
        edit.side_effect = ["12 тарелок для гостей.", expected]
        self.assertEqual(polish_message(source), (expected, ""))
        first, retry = edit.call_args_list
        self.assertEqual(first.args, (source, "lfm3"))
        self.assertEqual(retry.args, first.args)
        self.assertTrue(first.kwargs["revision"])
        self.assertFalse(retry.kwargs.get("revision"))
        self.assertIs(first.kwargs["cancelled"], retry.kwargs["cancelled"])

    @patch("smart.polish")
    def test_local_revision_keeps_negations_units_and_details(self, edit):
        for source, expected in [
            ('Давай уедем в 8, а не "давай в 10".', "Давай уедем в 10."),
            ("Не забудь купить 2 лимона. Нет, лучше 3.", "Не забудь купить 3 лимона."),
            ("Pack 5 towels, sorry, make that 7.", "Pack 7 towels."),
            ("Set the timer for 12, no, make that 15 minutes.", "Set the timer for 15 minutes."),
            ("Напечатай 4 копии, точнее 3, для архива.", "Напечатай 3 копии для архива."),
            ("Завтра выбери чай, ой, нет, кофе.", "Завтра выбери кофе."),
        ]:
            with self.subTest(source=source):
                edit.return_value = expected
                self.assertEqual(polish_message(source), (expected, ""))

    @patch("smart.polish")
    def test_local_revision_cannot_hide_unrelated_losses_or_alternatives(self, edit):
        for source, unsafe in [
            ("Сбор в 7, а не в 9.", "Сбор в 9."),
            ("Взять 8 или 12 ящиков?", "Взять 12 ящиков?"),
            ("Запиши 2 адреса и 3 телефона.", "Запиши 3 телефона."),
            ("Do you need 2 or actually 3 boxes?", "Do you need 3 boxes?"),
            ("It costs 15, not 50.", "It costs 50."),
            ("Buy 4 kg, actually 6, by Monday.", "Buy 6 by Monday."),
            ("Buy 4 kg, actually 6, by Monday.", "Buy 6 kg by Friday."),
            ("Pack 8, actually 9 bags for team 5.", "Pack 9 bags for team 6."),
            ("Не забудь купить 2 лимона. Нет, лучше 3.", "Забудь купить 3 лимона."),
            ("Нужно 10 мест, нет, лучше 15?", "Нужно 15 мест."),
            ("Can you come at 7 pm, actually 8?", "Can you come at 8 am?"),
            ('Она сказала "давай начнём в 7, нет, в 9".', 'Она сказала "давай начнём в 9".'),
            ("Завтра выбери чай, ой, нет, кофе.", "Завтра выбери воду."),
        ]:
            with self.subTest(source=source):
                edit.return_value = unsafe
                result, reason = polish_message(source)
                self.assertEqual(result, source)
                self.assertTrue(reason.startswith("Rewrite rejected"), reason)

    @patch("editing.HTTPConnection")
    def test_retry_uses_the_draft_and_preserves_a_request(self, connect):
        source = "I sent two jobs to Intake. I want you to check whether they were added correctly."
        unsafe = "I sent two jobs to Intake. I will check whether they were added correctly."
        corrected = "I sent two jobs to Intake. Please check whether they were added correctly."
        conn = connect.return_value
        response = conn.getresponse.return_value
        response.status = 200
        response.__iter__.side_effect = [
            iter([json.dumps({"message": {"content": reply}, "done": True}).encode()])
            for reply in [unsafe, corrected]
        ]
        self.assertEqual(polish_message(source), (corrected, ""))
        first, retry = [json.loads(c.args[2])["messages"] for c in conn.request.call_args_list]
        self.assertEqual(first[-1], retry[-1])
        self.assertEqual(retry[-1]["content"], f"Transcript:\n{source}\n\nEdited message:")
        self.assertNotEqual(first[0], retry[0])

    @patch("smart.polish")
    def test_second_attempt_must_pass_checks_and_reason_is_private(self, edit):
        draft = "Please check the 15 files in GitHub."
        edit.side_effect = ["I will check the 15 files in GitHub.", "Please check the 15 files in Telegram."]
        result, reason = polish_message(draft)
        self.assertEqual(result, draft)
        self.assertEqual(reason, "Rewrite rejected · check technical terms")
        self.assertEqual(edit.call_count, 2)

    @patch("smart.polish")
    def test_retry_uses_remaining_deadline(self, edit):
        started = Event()

        def delayed(text, editor, cancelled, copyedit=False):
            if not copyedit:
                return "I will check it."
            started.set()
            cancelled.wait(2)
            return ""

        edit.side_effect = delayed
        source = "Please check it."
        result, notice = polish_message(source, timeout=0.15)
        self.assertTrue(started.is_set())
        self.assertEqual((result, notice), (source, "Polish timed out"))
        self.assertTrue(edit.call_args.kwargs["cancelled"].is_set())

    @patch("editing.HTTPConnection")
    def test_complete_text_sent_once_to_local_editor(self, connect):
        source = "Let's meet with the team. Sometime next week. To review the design."
        merged = "Let's meet with the team next week to review the design."
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.__iter__.return_value = [json.dumps({"message": {"content": merged}, "done": True}).encode()]
        self.assertEqual(polish_message(source), (merged, ""))
        connect.assert_called_once_with("127.0.0.1", 11434, timeout=20)
        request = connect.return_value.request
        request.assert_called_once()
        body = json.loads(request.call_args.args[2])
        self.assertEqual(body["model"], "gemma4:e2b")
        self.assertEqual(body["messages"][-1],
                         {"role": "user", "content": f"Transcript:\n{source}\n\nEdited message:"})
        self.assertTrue(body["stream"])

    @patch("editing.HTTPConnection")
    def test_chat_editors_never_send_example_conversations(self, connect):
        response = connect.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"message":{"content":"OK"}}'
        for editor in ("qwen", "granite", "gemma"):
            for draft in ("Describe the sunrise.", "Расскажи о море."):
                with self.subTest(editor=editor, draft=draft):
                    polish(draft, editor)
                    system, user = json.loads(connect.return_value.request.call_args.args[2])["messages"]
                    self.assertEqual(system["role"], "system")
                    self.assertNotIn(draft, system["content"])
                    self.assertEqual(user["role"], "user")
                    self.assertEqual(user["content"].count(draft), 1)

    @patch("smart.polish", side_effect=lambda text, *_args, **_kwargs: text)
    def test_whole_message_selection_and_override(self, edit):
        for source, override, model in [
            ("Discuss the plan with Sam.", None, "gemma"),
            ("Обсудим план сегодня.", None, "gemma"),
            ("Проверь design review в Slack.", None, "gemma"),
            ("Мы возьмём 4 или 6 лодок?", None, "gemma"),
            ("Выбери шерсть, ой, нет, хлопок.", None, "lfm3"),
            ("Выход в 10, нет, в 11.", None, "lfm3"),
            ("Bring 3, actually 4 mugs.", None, "gemma"),
            ("Выход в 10, нет, в 11.", "gemma", "gemma"),
            ("Check the report.", "qwen", "qwen"),
        ]:
            self.assertEqual(polish_message(source, override), (source, ""))
            self.assertEqual(edit.call_args.args, (source, model))

    @patch("smart.polish")
    def test_unavailable_or_unsafe_rewrite_keeps_draft(self, edit):
        for original, reply in [
            ("Can you review this? I can help with the files.", "Can you review this and help with the files?"),
            ("Maybe it will take 15 minutes.", "Maybe it will take 50 minutes."),
            ("When can we meet? Where do we meet?", "We can meet tomorrow. Where do we meet?"),
            ("Can you check what else we can import?", "What else can we import?"),
            ("Hello team.\n\nCan we meet tomorrow?", "Hello team. Can we meet tomorrow?"),
            ("I might be available on Friday.", "I am available on Friday."),
        ]:
            edit.return_value = reply
            result, reason = polish_message(original)
            self.assertEqual(result, original)
            self.assertIn("rejected", reason)
        edit.side_effect = ConnectionRefusedError()
        result, reason = polish_message("Use the draft.")
        self.assertEqual(result, "Use the draft.")
        self.assertIn("unavailable", reason)

    @patch("smart.polish")
    def test_timeout_and_discard_dont_wait_for_cold_model(self, edit):
        discard = Event()
        def delayed(text, editor, cancelled):
            cancelled.wait(2)
            return ""
        edit.side_effect = delayed
        start = perf_counter()
        result, reason = polish_message("Hello.", timeout=0.02)
        self.assertLess(perf_counter() - start, 0.5)
        self.assertEqual(result, "Hello.")
        self.assertIn("timed out", reason)
        self.assertTrue(edit.call_args.kwargs["cancelled"].is_set())
        discard.set()
        self.assertEqual(polish_message("Hello.", discard=discard), ("Hello.", "Cancelled"))
        edit.assert_called_once()


class SmartTests(unittest.TestCase):
    def setUp(self):
        self.smart = SmartEditor("lfm3")
        self.addCleanup(self.smart.close)

    @patch("smart.polish")
    def test_simple_messages_are_instant(self, edit):
        self.smart.add("Встречаемся сегодня.")
        self.smart.add("До встречи!", final=True)
        result, status = self.smart.finish("Встречаемся сегодня. До встречи!", perf_counter())
        self.assertEqual(result, "Встречаемся сегодня. До встречи!")
        self.assertIn("only", status)
        edit.assert_not_called()

    @patch("smart.polish")
    def test_repair_across_segments_with_an_accepted_edit(self, edit):
        first = "Look I. Да."
        second = "I use dictant to write these messages."
        last = "The search page Из Freezing again."
        edit.return_value = "Look, I use Diktant to write these messages!"
        self.smart.add(first)
        self.smart.add(second)
        self.smart.add(last, final=True)
        result, status = self.smart.finish(" ".join([first, second, last]), perf_counter() + 1)
        edit.assert_called_once_with("Look, I use Diktant to write these messages.",
                                     "lfm3", cancelled=self.smart.cancelled)
        self.assertEqual(result, edit.return_value + " The search page is freezing again.")
        self.assertIn("1/1", status)

    @patch("smart.polish")
    def test_repair_when_final_segment_has_no_editor(self, edit):
        self.smart.add("The main page of our portal")
        self.smart.add("Из Freezing again.", final=True)
        raw = "The main page of our portal Из Freezing again."
        result, _ = self.smart.finish(raw, perf_counter())
        self.assertEqual(result, "The main page of our portal is freezing again.")
        edit.assert_not_called()

    @patch("smart.polish", side_effect=ConnectionRefusedError())
    def test_request_cleanup_sees_both_ends_of_take(self, _):
        parts = ["Can you check what other records we can import?", "Maybe we need to upgrade.",
                 "Profile data I can help you with this but yeah let's just check what we can actually import additionally."]
        for i, part in enumerate(parts):
            self.smart.add(part, final=i == len(parts) - 1)
        result, _ = self.smart.finish(" ".join(parts), perf_counter() + 1)
        self.assertEqual(result, " ".join(parts[:2]) + " I can help you with the profile data.")
        self.assertEqual(clean(result), result)

    @patch("smart.polish")
    def test_background_edit_can_span_short_segments(self, edit):
        first = "Everyone on this team are."
        second = "Responsible for their own features."
        edit.return_value = "Everyone on this team is responsible for their own features."
        self.smart.add(first)
        edit.assert_not_called()
        self.smart.add(second)
        self.smart.add("One more thing.", final=True)
        source = first + " " + second + " One more thing."
        result, status = self.smart.finish(source, perf_counter() + 1)
        self.assertEqual(result, edit.return_value + " One more thing.")
        edit.assert_called_once_with("Everyone on this team are responsible for their own features.",
                                     "lfm3", cancelled=self.smart.cancelled)
        self.assertIn("1/1", status)

    @patch("smart.polish")
    def test_order_and_final_fragment(self, edit):
        first = "These are the documents that is ready to sign."
        edit.return_value = "These are the documents that are ready to sign."
        self.smart.add(first)
        self.smart.add("Next week", final=True)
        result, status = self.smart.finish(first + " Next week", perf_counter() + 1)
        self.assertEqual(result, edit.return_value + " Next week")
        self.assertIn("1/1", status)

    @patch("smart.polish", return_value="The wrong earlier draft.")
    def test_correction_replaces_previous_block(self, edit):
        first = "Я бы хотел нам сегодня всем в 7 вечера встретиться."
        last = "Хотя нет, давай в 9 лучше."
        self.smart.add(first)
        self.smart.add(last, final=True)
        result, _ = self.smart.finish(first + " " + last, perf_counter() + 1)
        self.assertIn("в 9 вечера встретиться", result)
        self.assertNotIn("7", result)

    def test_deadline(self):
        started = Event()
        def delayed(text, editor, cancelled):
            started.set()
            cancelled.wait(2)
            return ""
        phrase = "I am writing a long sentence for this test."
        with patch("smart.polish", side_effect=delayed):
            self.smart.add(phrase)
            self.assertTrue(started.wait(1))
            start = perf_counter()
            result, status = self.smart.finish(phrase, start + 0.02)
            self.assertLess(perf_counter() - start, 0.5)
        self.assertTrue(self.smart.cancelled.is_set())
        self.assertEqual(result, phrase)
        self.assertIn("0/1", status)
        self.assertIn("1 late", status)

    def test_guard(self):
        self.assertFalse(safe_edit("Do not send it.", "Send it."))
        self.assertFalse(safe_edit("Прошу 15 700 рублей.", "Прошу 17 700 рублей."))
        self.assertFalse(safe_edit("Review нужен завтра.", "Нужен завтра."))
        self.assertTrue(safe_edit("I am ready.", "I'm ready."))
        self.assertFalse(needs_edit("В-третьих, напишите в офис и запросите нужный вам документ сегодня."))

    @patch("smart.polish")
    def test_cache_scoped_to_take(self, edit):
        phrase = "Your order is now ready to pick up today."
        edit.return_value = phrase
        self.smart.add(phrase)
        self.smart.add(phrase)
        _, status = self.smart.finish(phrase + " " + phrase, perf_counter() + 1)
        self.assertIn("0/2", status)
        self.assertIn("2 unchanged", status)
        edit.assert_called_once()

    @patch("smart.polish")
    def test_counts_only_real_edits_and_retries_after_timeout(self, edit):
        first = "This is the first sentence of my long message."
        second = "The meeting will take place on Friday at 7."
        third = "The documents we have been waiting for is ready."
        fixed = third.replace("is ready", "are ready")
        edit.side_effect = [TimeoutError("timed out"), second.replace("7", "8"), fixed]
        for part in (first, second, third):
            self.smart.add(part)
        result, status = self.smart.finish(" ".join([first, second, third]), perf_counter() + 1)
        self.assertEqual(result, " ".join([first, second, fixed]))
        for part in ("1/3", "1 rejected", "1 failed", "timed out"):
            self.assertIn(part, status)

    @patch("smart.polish", side_effect=ConnectionRefusedError("offline"))
    def test_ollama_down(self, edit):
        phrase = "The words just need to be written out in full."
        self.smart.add(phrase)
        result, status = self.smart.finish(phrase, perf_counter() + 1)
        self.assertEqual(result, phrase)
        self.assertIn("offline", status)


class CaptureTests(unittest.TestCase):
    def test_silence_skipped(self):
        model = Mock()
        with closing(Session(model)) as session:
            for _ in range(500):
                session.add(bytes(FRAME_BYTES))
            self.assertEqual(session.finish(), ("", 0))
            model.recognize.assert_not_called()

    def test_five_minutes_continuous(self):
        lengths = []

        def recognize(signal):
            lengths.append(len(signal))
            return str(len(lengths))

        with closing(Session(Mock(recognize=recognize))) as session:
            session.vad = Mock(is_speech=lambda *_: True)
            for _ in range(LIMIT):
                session.add(b"\x01" * FRAME_BYTES)
            self.assertGreater(len(session.jobs), 1)
            text, _ = session.finish()
        self.assertEqual(text.split(), [str(i + 1) for i in range(len(lengths))])
        # Only the last segment may have been padded up to one second.
        self.assertGreaterEqual(sum(lengths), SAMPLES * LIMIT)
        self.assertLess(sum(lengths), SAMPLES * LIMIT + 16000)

    @unittest.skipUnless(sys.platform == "win32", "Windows console keys")
    @patch("diktant.sd.RawInputStream")
    def test_microphone_stop_and_discard(self, stream):
        stream.return_value.__enter__.return_value.read.return_value = (bytes(FRAME_BYTES), False)
        with patch("msvcrt.kbhit", return_value=True), patch("msvcrt.getwch", side_effect=["\r", "\x1b"]):
            with closing(Session(Mock())) as session, redirect_stdout(io.StringIO()):
                self.assertIsNotNone(diktant.microphone(session, None))
                self.assertIsNone(diktant.microphone(session, None))
        self.assertEqual(stream.return_value.__exit__.call_count, 2)


if __name__ == "__main__":
    unittest.main()
