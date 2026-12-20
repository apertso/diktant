"""Windows capture and formatting. Only the desktop can commit a finished take."""

import math
import re
from contextlib import closing, contextmanager, ExitStack
from dataclasses import dataclass, field
from pathlib import Path
from threading import Event
from time import perf_counter

import numpy as np
import sounddevice as sd
from PySide6.QtCore import QThread, Signal

from cloud_keys import CloudError
from editing import clean
from smart import GroqReview, polish_message, polish_note
from speech import FRAMES_PER_SECOND, LIMIT, RATE, SAMPLES, Session, load_asr
from . import azure_speech


def substitute(text, words):
    # Apply once, longest first, so replacements can never cascade.
    if not words:
        return text
    lookup = {name.lower(): value for name, value in words.items()}
    keys = sorted(lookup, key=len, reverse=True)
    pattern = r"(?<!\w)(?:" + "|".join(map(re.escape, keys)) + r")(?!\w)"
    return re.sub(pattern, lambda m: lookup.get(m.group().lower(), m.group()), text, flags=re.IGNORECASE)


def devices():
    items = {}
    for index, info in enumerate(sd.query_devices()):
        if info["max_input_channels"]:
            api = sd.query_hostapis(info["hostapi"])["name"]
            if api not in ("MME", "Windows WASAPI", "Windows DirectSound"):
                continue
            name = f"{info['name']}  ·  {api.removeprefix('Windows ')}"
            items[name] = index
    return items


def input_options(device):
    return {
        "device": device,
        "channels": 1,
        "samplerate": RATE,
        "blocksize": SAMPLES,
        "dtype": "int16",
        "latency": "low",
    }


class Microphone:
    """Keep the Windows device open but stopped between user-initiated takes."""

    def __init__(self, factory=sd.RawInputStream):
        self.factory = factory
        self.stream = None
        self.device = None
        self.prepared = False

    def close(self):
        if self.stream is not None:
            self.stream.close()
            self.stream = None

    def _open(self, device):
        options = input_options(device)
        if device is not None and self.factory is sd.RawInputStream:
            api = sd.query_devices(device)["hostapi"]
            if sd.query_hostapis(api)["name"] == "Windows WASAPI":
                options["extra_settings"] = sd.WasapiSettings(auto_convert=True)
        return self.factory(**options)

    def prepare(self, device, enabled):
        # Called at startup or when choosing another input, never during a take.
        if device != self.device or not enabled:
            self.close()
        self.device, self.prepared = device, enabled
        if enabled and self.stream is None:
            try:
                # Constructing the stream does not start it. No audio callback or pre-roll.
                self.stream = self._open(device)
            except (sd.PortAudioError, ValueError):
                # A disconnected device may return by the time the user dictates.
                self.stream = None

    @contextmanager
    def __call__(self, *, device, **_options):
        try:
            if device != self.device:
                self.close()
                self.device = device
            if self.stream is None:
                self.stream = self._open(device)
            try:
                self.stream.start()
            except sd.PortAudioError:
                # Retire stale handles after sleep or device reconnect.
                self.close()
                self.stream = self._open(device)
                self.stream.start()
            try:
                yield self.stream
            finally:
                # Discard unread buffers on stop and cancellation.
                self.stream.abort()
        except Exception:
            self.close()
            raise
        finally:
            if not self.prepared:
                self.close()


@dataclass
class Take:
    device: int | None
    cleanup: str
    terms: dict
    stop: Event = field(default_factory=Event)
    discard: Event = field(default_factory=Event)
    stopped_at: float | None = None
    audio: bytearray | None = field(default=None, repr=False)
    azure_resource: str = ""

    def request_stop(self):
        if self.stopped_at is None:
            self.stopped_at = perf_counter()
        self.stop.set()


@dataclass
class Draft:
    text: str
    original: str
    seconds: float
    lost: bool = False
    notice: str = ""
    edit_summary: str = ""
    review: GroqReview | None = None
    review_terms: dict | None = None
    delivery_issue: str = ""
    recording: Path | None = None
    recording_issue: str = ""
    recognition: str = "GigaAM"
    recognition_issue: str = ""

    @property
    def available_recording(self):
        try:
            return self.recording if self.recording and self.recording.is_file() else None
        except OSError:
            return None

    @property
    def fallback_note(self):
        return polish_note(self.notice)

    @property
    def history_note(self):
        notes = self.delivery_issue, self.recording_issue, self.recognition_issue, self.fallback_note, self.edit_summary
        return " · ".join(filter(None, notes))

    def cancel_review(self):
        if self.review:
            self.review.abort.set()
            self.review = self.review_terms = None

    def poll_review(self):
        """Only offer a checked, different result. Never mutate the delivered text."""
        reply = self.review.poll()
        if reply is None:
            return None
        text, issue = reply
        suggestion = substitute(text, self.review_terms) if not issue else ""
        self.review = self.review_terms = None
        if issue:
            return "", issue
        if not suggestion or suggestion == self.text:
            return "", "Groq returned no changes"
        return suggestion, ""


def record(model, take, opened, progress, finishing, stream_factory=sd.RawInputStream):
    with ExitStack() as stack:
        local = stack.enter_context(closing(Session(model))) if model is not None or not take.azure_resource else None
        azure = None
        pcm = take.audio
        count = 0
        lost = False
        with stream_factory(**input_options(take.device)) as stream:
            opened()
            if take.azure_resource and not take.discard.is_set():
                azure = stack.enter_context(closing(azure_speech.Recognition(take.azure_resource, take.discard)))
                if pcm is None:
                    pcm = bytearray()  # Volatile only. Saving recordings is independent.
            while not take.stop.is_set() and count < LIMIT:
                data, overflow = stream.read(SAMPLES)
                lost |= overflow
                if pcm is not None:
                    pcm.extend(data)
                if local:
                    local.add(bytes(data))
                count += 1
                if count % 2 == 0:
                    samples = np.frombuffer(data, dtype="<i2").astype(np.float32)
                    rms = float(np.sqrt(np.mean(samples * samples)))
                    progress(count / FRAMES_PER_SECOND, min(1.0, math.log1p(rms / 90) / 3.8))
            stopped = take.stopped_at if take.stopped_at is not None else perf_counter()
            finishing()
        if take.discard.is_set():
            return None
        review = None
        if take.cleanup == "Groq (cloud)" and not lost:
            review = GroqReview(stopped)
            review.client.preconnect(stopped, take.discard)
        text = recognition_issue = ""
        recognition = "GigaAM"
        if azure and pcm and not lost:
            text, recognition_issue = azure.finish(pcm, stopped)
            if take.discard.is_set():
                return None
            if text:
                recognition = azure_speech.MODEL
        if not text:
            if not local:
                if recognition_issue:
                    raise CloudError(recognition_issue)
                return None
            text, _ = local.finish()
            if recognition_issue:
                if not text:
                    raise CloudError(recognition_issue)
                recognition_issue += " · Used GigaAM"
        if not text or take.discard.is_set():
            return None
        notice = edit_summary = ""
        if take.cleanup == "Groq (cloud)":
            # Groq needs the full speech context, including false starts and revisions.
            if lost:
                result = text
                edit_summary = "Groq skipped · Some audio was lost"
            else:
                ready = perf_counter()
                result, notice = polish_message(text, "groq", stopped=stopped, discard=take.discard,
                                                review=review)
                elapsed = perf_counter() - ready
                # Compare before dictionary replacements. Keep the diagnosis in
                # session history, out of the pasted text and success notifications.
                if notice:
                    status = "Groq" if "Groq" not in notice else ""
                elif result != text:
                    status = "Groq edited"
                else:
                    status = "Groq returned no changes"
                timing = f"{(ready - stopped) * 1000:.0f} ms to draft · {elapsed * 1000:.0f} ms editing"
                edit_summary = f"{status} · {timing}" if status else timing
                if review.job is not None:
                    notice = "Groq missed the insertion deadline"
                    edit_summary = timing
        else:
            result = clean(text) or text
            if not lost:
                result, notice = polish_message(result, discard=take.discard)
        if take.discard.is_set():
            return None
        draft = Draft(substitute(result, take.terms), text, count / FRAMES_PER_SECOND,
                      lost, notice, edit_summary, recognition=recognition, recognition_issue=recognition_issue)
        if review and review.job is not None:
            draft.review = review
            draft.review_terms = take.terms
        return draft


class Loader(QThread):
    loaded = Signal(object)

    def run(self):
        try:
            model = load_asr()
        except Exception:  # noqa: BLE001 - model backends raise private types at this thread boundary
            model = None
        self.loaded.emit(model)


class Recorder(QThread):
    opened = Signal()
    progress = Signal(float, float)
    finishing = Signal()
    result = Signal(object, str)

    def __init__(self, model, take, stream_factory=sd.RawInputStream):
        super().__init__()
        self.model, self.take, self.stream_factory = model, take, stream_factory

    def run(self):
        try:
            draft = record(
                self.model,
                self.take,
                self.opened.emit,
                self.progress.emit,
                self.finishing.emit,
                self.stream_factory,
            )
            self.result.emit(draft, "" if draft else "No speech detected")
        except sd.PortAudioError:
            self.result.emit(None, "Check microphone in Settings")
        except CloudError as exc:
            self.result.emit(None, str(exc))
        except Exception:  # noqa: BLE001 - always return to idle, including native decoder errors
            self.result.emit(None, "Couldn’t transcribe. Try again.")
