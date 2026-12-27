"""Optional whole-message editing. Only an explicit Gemini selection uses the key."""

from http.client import HTTPException, HTTPSConnection
import json

from evals.reference.cloud_keys import CloudError as GeminiError, KeyStore
from evals.reference.editing import MESSAGE_INSTRUCTIONS


MODEL = "gemini-3.5-flash-lite"
TIMEOUT = 8
keys = KeyStore("Gemini")
_INSTRUCTIONS = MESSAGE_INSTRUCTIONS + """
Resolve explicit self-corrections in place. Keep units, contrasts, alternatives and technical terms. Correct recognition errors only when unambiguous. Return plain text."""


def _read_reply(response):
    if response.status in (400, 401, 403):
        raise GeminiError("Check Gemini key or access")
    if response.status == 429:
        raise GeminiError("Gemini quota limit")
    if response.status != 200:
        raise GeminiError("Gemini unavailable")
    try:
        data = json.loads(response.read(256 * 1024))
        candidate, = data["candidates"]
        if candidate["finishReason"] != "STOP":
            raise GeminiError("Gemini reply incomplete")
        parts = candidate["content"]["parts"]
        text = "".join(part["text"] for part in parts if not part.get("thought")).strip()
        if text and "\0" not in text:
            return text
    except (KeyError, ValueError, TypeError, AttributeError, RecursionError):
        pass
    raise GeminiError("No usable Gemini reply")


def rewrite(draft, cancelled):
    key = keys.load()
    body = {
        "systemInstruction": {"parts": [{"text": _INSTRUCTIONS}]},
        "contents": [{"role": "user", "parts": [{"text": draft}]}],
        "generationConfig": {"maxOutputTokens": 4096},
    }
    # A fixed HTTPS destination, no redirects and no key in the URL.
    conn = HTTPSConnection("generativelanguage.googleapis.com", timeout=TIMEOUT)
    try:
        if cancelled():
            return ""
        conn.connect()
        if cancelled():  # Esc or the deadline during DNS / TLS setup
            return ""
        conn.request("POST", f"/v1beta/models/{MODEL}:generateContent",
                     json.dumps(body, ensure_ascii=False).encode("utf-8"),
                     {"Content-Type": "application/json", "x-goog-api-key": key})
        return _read_reply(conn.getresponse())
    except TimeoutError:
        raise GeminiError("Gemini timed out") from None
    except (OSError, HTTPException, ValueError):
        raise GeminiError("Gemini unavailable") from None
    finally:
        conn.close()
