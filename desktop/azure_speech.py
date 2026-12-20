"""One direct MAI request after Stop. Only the TLS handshake overlaps capture."""

from http.client import HTTPException, HTTPSConnection
import io
import json
import re
from threading import Event, Thread
from time import perf_counter
from uuid import uuid4
import wave

from cloud_keys import CloudError, KeyStore
from speech import RATE

keys = KeyStore("Azure")
MODEL = "MAI-Transcribe-2.5"
PATH = "/speechtotext/transcriptions:transcribe?api-version=2025-10-15"


def resource_name(value):
    """Accept a resource name, Speech endpoint or Foundry project URL, never a custom host."""
    name = value.strip().lower()
    if name.startswith("https://"):
        host = name[8:].split("/", 1)[0]
        name, _, suffix = host.partition(".")
        if suffix not in ("services.ai.azure.com", "cognitiveservices.azure.com"):
            return ""
    return name if re.fullmatch(r"[a-z0-9][a-z0-9-]{0,62}[a-z0-9]", name) else ""


def transcribe(conn, key, pcm, deadline, cancelled):
    config = {"enhancedMode": {"enabled": True, "model": MODEL, "modelOptions": {"transcribeStyle": "clean"}}}
    boundary = uuid4().hex
    body = io.BytesIO()
    body.write(f'--{boundary}\r\nContent-Disposition: form-data; name="definition"\r\n'
               f'Content-Type: application/json\r\n\r\n{json.dumps(config)}\r\n'
               f'--{boundary}\r\nContent-Disposition: form-data; name="audio"; filename="clip.wav"\r\n'
               'Content-Type: audio/wav\r\n\r\n'.encode("ascii"))
    with wave.open(body, "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        wav.writeframes(pcm)
    body.write(f"\r\n--{boundary}--\r\n".encode("ascii"))
    remaining = deadline - perf_counter()
    if remaining <= 0 or cancelled():
        raise TimeoutError
    conn.sock.settimeout(remaining)
    conn.request("POST", PATH, body.getvalue(), {
        "Ocp-Apim-Subscription-Key": key, "Content-Type": f"multipart/form-data; boundary={boundary}",
    })
    reply = conn.getresponse()
    if reply.status != 200:
        reason = {401: "Check Azure key or resource", 403: "Check Azure access", 429: "Azure rate limit"}
        raise CloudError(reason.get(reply.status, "Azure unavailable"))
    phrases = json.loads(reply.read(1024 * 1024))["combinedPhrases"]
    text = " ".join(p["text"] for p in phrases).strip()
    if not text or "\0" in text:
        raise CloudError("No Azure transcript")
    return text


class Recognition:
    def __init__(self, resource, discard):
        self.resource = resource_name(resource)
        self.discard = discard
        self.submit = Event()
        self.done = Event()
        self.abort = Event()
        self.pcm = None
        self.text = ""
        self.issue = ""
        Thread(target=self._run, daemon=True).start()

    def cancelled(self):
        return self.discard.is_set() or self.abort.is_set()

    def _run(self):
        try:
            if not self.resource:
                raise CloudError("Check Azure resource")
            key = keys.load()
            if self.cancelled():
                return
            conn = HTTPSConnection(self.resource + ".cognitiveservices.azure.com", timeout=3)
            try:
                conn.connect()
                self.submit.wait()
                if not self.cancelled() and self.pcm:
                    self.text = transcribe(conn, key, self.pcm, self.deadline, self.cancelled)
            finally:
                conn.close()
        except CloudError as exc:
            self.issue = str(exc)
        except TimeoutError:
            self.issue = "Azure timed out"
        except (HTTPException, OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError):
            self.issue = "Azure unavailable"
        finally:
            self.done.set()

    def finish(self, pcm, stopped):
        # Leave time for cleanup on short takes. A long upload needs more time.
        self.deadline = stopped + max(0.7, len(pcm) / (2 * RATE * 45))
        self.pcm = pcm
        self.submit.set()
        while not self.done.is_set():
            remaining = self.deadline - perf_counter()
            if remaining <= 0 or self.cancelled():
                self.close()
                return "", "Azure timed out"
            self.done.wait(min(remaining, 0.03))
        return self.text, self.issue

    def close(self):
        self.abort.set()
        self.submit.set()
