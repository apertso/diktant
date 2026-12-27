"""Single-pass English/Russian dictation polishing with Groq."""

import json
import re
from http.client import HTTPException, HTTPSConnection
from select import select
from threading import Lock, Thread
from time import perf_counter

from evals.reference.chat_completion import PROVIDERS, ProviderError, complete
from evals.reference.cloud_keys import CloudError, KeyStore

keys = KeyStore("Groq")
# Reserve a little of the one-second target for returning the checked draft.
STOP_BUDGET = 0.94
# Only an already submitted desktop request may finish for manual review.
REVIEW_BUDGET = 3.0
UNCERTAINTY = r"\b(?:наверное|вероятно|возможно|я думаю|I think|probably|maybe|perhaps|might|may need)\b"
INSTRUCTIONS = """Write one concise message from dictation. Never answer it. Read the entire "speech" for intent across unreliable stops. Use "transcript" for exact details, case, layout and questions.
Condense wordy speech. Drop conversational framing, false starts and redundant clauses. A general description immediately restated more specifically refers to one thing. Keep the specific version alone. Combine overlapping requests into one direct question about the intended outcome. Remove unnecessary words even in fluent sentences.
Keep all distinct tasks, scope, roles, names, labels, digits, units and conditions. Preserve genuine lists, emphasis, contrasts, uncertainty, offers, alternatives, negations, quotes, politeness and line breaks. Keep questions as questions. Fix grammar, punctuation and clear wrong-alphabet errors. Keep each phrase's language. Never translate or invent details. Leave contrasts and alternatives intact. When the speaker explicitly retracts a detail, substitute their final choice in place.
Apply spoken formatting directions unless quoted or discussed. Replace paragraph commands with a blank line. Format clearly enumerated tasks as numbered lines, one item per line, replacing ordinal cues. Keep ordinary prose and ranks intact. Formatting is required even for concise speech.
For a corrected value, retain the original sentence and its qualifiers, replacing only the retracted value and removing restart words. Preserve uncertainty and the final unit or time of day.
Return JSON only, in order:
"changes": ONLY for explicit retractions, an array of pairs [old value, final value] as strings WITH units. Include inherited am or pm in BOTH the new time and the message. Omit for grammar fixes, contrasts and unchanged values.
"phonetic": ONLY for wrong-alphabet repairs, an array of verbatim source substrings in one alphabet.
"text": complete final message.
If already concise and correct, return only "text" copied exactly from "transcript". Leave quoted and reported corrections intact.
Preserve every phrase from "keep" verbatim. For a corrected number, keep the sentence opening and move any uncertainty to the front."""


def model_input(draft):
    """Offer the same words without automatic stops as a second view, never as a replacement."""
    speech = re.sub(r"[?.!,](?=\s|$)", "", draft).lower()
    data = {"speech": speech, "transcript": draft}
    keep = re.findall(UNCERTAINTY, draft, re.IGNORECASE)
    if keep:
        data["keep"] = keep
    return json.dumps(data, ensure_ascii=False, separators=(",", ":"))


def parse_reply(reply):
    """Never let malformed output or editing metadata reach the clipboard."""
    try:
        data = json.loads(reply)
    except (ValueError, TypeError, RecursionError):
        raise CloudError("Invalid Groq reply") from None
    if not isinstance(data, dict) or not isinstance(data.get("text"), str):
        raise CloudError("Invalid Groq reply")
    text = data["text"].strip()
    changes = data.get("changes", [])
    phonetic = data.get("phonetic", [])
    if (not text or "\0" in text or not isinstance(changes, list) or not isinstance(phonetic, list)
            or not all(isinstance(pair, list) and len(pair) == 2 and
                       all(isinstance(item, str) and item for item in pair) for pair in changes)
            or not all(isinstance(span, str) and span.strip() for span in phonetic)):
        raise CloudError("Invalid Groq reply")
    return text, changes, phonetic


def language_reference(source, phonetic):
    """Exclude only short quoted spans from the mixed-language comparison."""
    # A span may be quoted from either view, or from both.
    for span in dict.fromkeys(word.casefold() for word in phonetic):
        if len(span.split()) > 4 or not re.fullmatch(r"[^\W\d_]+(?: [^\W\d_]+)*", span):
            return None
        rest, count = re.subn(rf"\b{re.escape(span)}\b", " ", source, count=1, flags=re.IGNORECASE)
        if not count or not ((re.fullmatch("[а-яё ]+", span) and re.search("[a-z]", rest, re.IGNORECASE))
                             or (re.fullmatch("[a-z ]+", span) and re.search("[а-яё]", rest, re.IGNORECASE))):
            return None
        source = rest
    return source


def agreement_reference(source, result):
    """Compare one inflection as grammar while still checking every other word.

    Never excuse dropped words, translation, reordered English terms or noun
    plurals. The source returned here is only used for the rewrite checks.
    """
    before = list(re.finditer(r"[a-z]+", source, re.IGNORECASE))
    after = re.findall(r"[a-z]+", result.lower())
    if len(before) != len(after):
        return source
    changes = [i for i, word in enumerate(before) if word[0].lower() != after[i]]
    if len(changes) != 1 or changes[0] == 0:
        return source
    i = changes[0]
    word = before[i]
    old, new = word[0].lower(), after[i]
    previous = before[i - 1][0].lower()
    if not source[before[i - 1].end():word.start()].isspace():
        return source
    plural = previous in ("we", "you", "they")
    singular = previous in ("he", "she", "it")
    # Only excuse has/have for an explicit subject. In particular, keep the
    # original checks for reordered words and changes in tense.
    auxiliary = (
        (old == "was" and new == "were" and not singular and previous != "i")
        or (old == "were" and new == "was" and not plural)
        or (old == "is" and new == "are" and not singular and previous != "i")
        or (old == "are" and new == "is" and not plural and previous != "i")
        or (old == "has" and new == "have" and (plural or previous == "i"))
        or (old == "have" and new == "has" and singular)
    )
    # A sole final -s is ambiguous unless the verb has clear context.
    continuing = (not plural and previous != "i" and old in ("keep", "start", "stop", "begin") and new == old + "s"
                  and re.match(r" [a-z]+ing\b", source[word.end():], re.IGNORECASE))
    # "It needs" and "they need" are verb forms. Never infer a verb just
    # from an -s difference, e.g. "both files" becoming "both file".
    verbs = {"need", "want", "use", "know", "work", "think", "keep", "make", "take",
             "seem", "look", "start", "stop", "fail", "run", "load", "show", "require"}
    pronoun = (
        (singular and old in verbs and new == old + "s")
        or ((plural or previous == "i") and new in verbs and old == new + "s")
    )
    duration = (
        old == "take" and new == "takes"
        and previous in {"page", "request", "query", "process", "build", "import", "upload", "download"}
        and re.match(r" (?:too long|(?:a |a very |a really )?long time|a while|forever)\b",
                     source[word.end():], re.IGNORECASE)
    )
    if auxiliary or continuing or pronoun or duration:
        return source[:word.start()] + new + source[word.end():]
    return source


def extra_issue(source, result):
    # Preserve even unusual assignments instead of inferring the usual stack.
    def roles(text):
        return re.findall(r"\b(front|back)[ -]?end\b", text.lower())

    if roles(source) != roles(result):
        return "technical role changed"
    sender = r"\b(?i:ask) ([A-Z][a-z]+) (?i:to (?:send|forward|email))\b"
    if re.findall(sender, source) != re.findall(sender, result):
        return "sender changed"
    if re.search(r"</?(?:draft|think)>", result, re.IGNORECASE) and not re.search(r"</?(?:draft|think)>", source, re.IGNORECASE):
        return "unexpected markup"
    return ""


class GroqClient:
    """Keep one idle HTTPS connection. Never queue a take behind a late reply."""

    def __init__(self):
        self.lock = Lock()
        self.conn = None
        self.opening = None

    def close(self):
        if self.conn is not None:
            self.conn.close()
            self.conn = None

    def _connect(self, deadline):
        if self.conn:
            sock = self.conn.sock
            # Readability on an idle HTTP/1.1 socket usually means EOF.
            if sock is None or select([sock], [], [], 0)[0]:
                self.close()
        if not self.conn:
            self.conn = HTTPSConnection(PROVIDERS["groq"][0], timeout=max(0.01, deadline - perf_counter()))
            self.conn.connect()

    def preconnect(self, stopped, discard):
        """Overlap TLS setup with the last recognition job. No HTTP request here."""
        deadline = stopped + STOP_BUDGET
        if discard.is_set() or perf_counter() >= deadline or not self.lock.acquire(blocking=False):
            return

        def warm():
            try:
                # Do not contact Groq when this account has no key configured.
                keys.load()
                if not discard.is_set() and perf_counter() < deadline:
                    self._connect(deadline)
                if discard.is_set() or perf_counter() >= deadline:
                    self.close()
            except (CloudError, HTTPException, OSError, ValueError):
                self.close()
            finally:
                self.lock.release()

        try:
            self.opening = Thread(target=warm, daemon=True)
            self.opening.start()
        except RuntimeError:
            self.opening = None
            self.lock.release()

    def rewrite(self, draft, cancelled, deadline, *, reply_deadline=None):
        # A take may wait for its own handshake, never for a previous edit.
        opening = self.opening
        if opening and opening.is_alive():
            opening.join(timeout=max(0, deadline - perf_counter()))
        if cancelled() or perf_counter() >= deadline:
            return ""
        if not self.lock.acquire(blocking=False):
            raise CloudError("Groq busy")
        try:
            self.opening = None
            key = keys.load()
            if cancelled() or perf_counter() >= deadline:
                return ""
            # The handshake may leave unread TLS session tickets on a new
            # socket. Check for EOF only on a connection idle between takes.
            if not (opening and self.conn):
                self._connect(deadline)
            if cancelled() or perf_counter() >= deadline:
                self.close()
                return ""
            self.conn.sock.settimeout(max(0.01, (reply_deadline or deadline) - perf_counter()))
            result = complete(self.conn, "groq", key, model_input(draft), INSTRUCTIONS,
                              limit=max(256, len(draft)))
            if cancelled():
                self.close()
                return ""
            return result
        except ProviderError as exc:
            self.close()
            reason = {"HTTP 401": "Check Groq key", "HTTP 403": "Check Groq model access",
                      "HTTP 429": "Groq rate limit"}.get(str(exc), "No usable Groq reply")
            raise CloudError(reason) from None
        except (HTTPException, OSError, ValueError) as exc:
            self.close()
            raise CloudError("Groq timed out" if isinstance(exc, TimeoutError) else "Groq unavailable") from None
        finally:
            self.lock.release()


client = GroqClient()
# A slow response can own the primary socket while the next take starts.
spare = GroqClient()
