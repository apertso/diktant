"""Split 16 kHz, mono, signed PCM16 at pauses and transcribe on one worker."""

from concurrent.futures import ThreadPoolExecutor
import os
from time import perf_counter

import numpy as np
import webrtcvad

RATE = 16000
FRAMES_PER_SECOND = 50
SAMPLES = RATE // FRAMES_PER_SECOND
FRAME_BYTES = SAMPLES * 2
LIMIT = 300 * FRAMES_PER_SECOND
# Give a continuous phrase a little more room before forcing a cut. Six
# seconds split spoken amounts and technology names in the audio fixtures.
MAX_SEGMENT = 15 * FRAMES_PER_SECOND // 2
REVISION = "a4c476374f33b39f014838dc0e7fb2232e4700d0"
RECOGNIZERS = {
    "gigaam": ("gigaam-v4-e2e-rnnt", REVISION),
    "parakeet": ("nemo-parakeet-tdt-0.6b-v3", "36f28a2de19134f6ff12d6fe9da639041b92ae7f"),
}


def load_asr(download=False, *, recognizer="gigaam"):
    if not download:
        os.environ["HF_HUB_OFFLINE"] = "1"
    import onnx_asr
    import onnxruntime as rt

    options = rt.SessionOptions()
    options.intra_op_num_threads = 3
    options.add_session_config_entry("session.intra_op.allow_spinning", "0")
    model_name, revision = RECOGNIZERS[recognizer]
    model = onnx_asr.load_model(
        model_name, revision=revision, quantization="int8",
        providers=["CPUExecutionProvider"], sess_options=options,
    )
    model.recognize(np.zeros(RATE, dtype=np.float32))
    return model


def recognize(model, pcm):
    signal = np.frombuffer(pcm, dtype="<i2").astype(np.float32) / 32768
    if signal.size < RATE:
        signal = np.pad(signal, (0, RATE - signal.size))
    start = perf_counter()
    text = model.recognize(signal).strip()
    return text, perf_counter() - start


class Session:
    """One utterance. Only completed segments go to the background worker."""

    def __init__(self, model, on_segment=None):
        self.model = model
        self.on_segment = on_segment
        self.vad = webrtcvad.Vad(1)
        self.worker = ThreadPoolExecutor(max_workers=1)
        self.frames = []
        self.speech = []
        self.jobs = []
        self.count = 0
        self.quiet = 0
        self.forced = 0

    def add(self, frame):
        voiced = self.vad.is_speech(frame, RATE)
        self.count += 1
        self.frames.append(frame)
        self.speech.append(voiced)
        self.quiet = 0 if voiced else self.quiet + 1
        size = len(self.frames)
        if self.quiet == size and size > 10:
            # Keep 200 ms of leading context while skipping long silences.
            self._cut(size - 10)
        elif self.quiet >= 12 and size >= 150:
            self._cut(size - 6)
        elif size >= MAX_SEGMENT:
            # Choose the quietest 120 ms gap in the last three seconds.
            signal = np.frombuffer(b"".join(self.frames[-150:]), "<i2").astype(np.float32)
            energy = (signal ** 2).reshape(-1, SAMPLES).mean(axis=1)
            valley = int(np.argmin(np.convolve(energy, np.ones(6), mode="valid"))) + 3
            self._cut(size - 150 + valley)
            self.forced += 1

    def _transcribe(self, pcm, final):
        text, elapsed = recognize(self.model, pcm)
        if self.on_segment and text:
            self.on_segment(text, final)
        return text, elapsed

    def _cut(self, end, final=False):
        if sum(self.speech[:end]) >= 4:
            pcm = b"".join(self.frames[:end])
            self.jobs.append(self.worker.submit(self._transcribe, pcm, final))
        del self.frames[:end]
        del self.speech[:end]
        self.quiet = min(self.quiet, len(self.frames))

    def finish(self):
        self._cut(len(self.frames), final=True)
        results = [job.result() for job in self.jobs]
        text = " ".join(line for line, _ in results if line)
        return text, sum(elapsed for _, elapsed in results)

    def close(self):
        self.worker.shutdown(wait=True, cancel_futures=True)
