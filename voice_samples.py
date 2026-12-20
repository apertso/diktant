"""Collect ten opt-in microphone samples locally, or replay accepted clips through local GigaAM."""

import argparse
from contextlib import closing
from hashlib import sha256
import io
import json
from pathlib import Path
import wave

import sounddevice as sd

from benchmark_asr import load_reviews, score, summary
from speech import FRAME_BYTES, FRAMES_PER_SECOND, RATE, SAMPLES, Session, load_asr

FOLDER = Path(__file__).resolve().parent / "voice-samples"
PROMPTS = (
    "Commit.",
    "Commit the changes and push them to the main branch.",
    "The camera on my laptop stopped working yesterday.",
    "Please check the last commit and run the tests again.",
    "Open the terminal and show me the deployment logs.",
    "Can we move the meeting to Wednesday? Actually, Thursday works better.",
    "Проверь, пожалуйста, почему приложение перестало отвечать.",
    "Не отправляй отчёт, пока я не проверю цифры.",
    "Посмотри последний commit и открой pull request.",
    "Давай обсудим новый дизайн после code review.",
)


def playback(session, path):
    with wave.open(str(path), "rb") as wav:
        if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (RATE, 1, 2):
            raise ValueError(f"{path.name}: expected 16 kHz mono PCM16 WAV")
        while data := wav.readframes(SAMPLES):
            session.add(data.ljust(FRAME_BYTES, b"\0"))


def capture(device):
    import msvcrt

    frames = []
    with sd.RawInputStream(device=device, channels=1, samplerate=RATE, blocksize=SAMPLES,
                           dtype="int16", latency="low") as mic:
        print("Recording now. Enter stops, Esc discards. Maximum 30 seconds.", flush=True)
        for _ in range(30 * FRAMES_PER_SECOND):
            data, lost = mic.read(SAMPLES)
            if lost:
                print("Audio dropped. Please try again.")
                return
            frames.append(bytes(data))
            if msvcrt.kbhit():
                key = msvcrt.getwch()
                if key == "\x1b":
                    return
                if key == "\r":
                    break
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", ""))
        wav.writeframes(b"".join(frames))
    return buf.getvalue()


def collect(folder):
    import winsound

    folder.mkdir(exist_ok=True)
    device = None  # System default input
    print(f"Diktant voice samples\nMicrophone: {sd.query_devices(device, 'input')['name']}")
    print(f"Accepted recordings stay in {folder}\nNo uploads during recording. Read naturally or edit the prompt.")
    for index, prompt in enumerate(PROMPTS, 1):
        path = folder / f"{index:02}.wav"
        while not path.exists():
            print(f"\n{index}/{len(PROMPTS)}   {prompt}")
            choice = input("Enter to start, E to edit, Q to quit and resume later > ").lower()
            if choice == "q":
                return
            if choice == "e":
                prompt = input("What will you say? ").strip() or prompt
                continue
            if choice:
                continue
            audio = capture(device)
            if not audio:
                continue
            while True:
                choice = input("Enter to save, P to play, R to retry, Q to discard and quit > ").lower()
                if choice == "p":
                    winsound.PlaySound(audio, winsound.SND_MEMORY)
                elif choice == "q":
                    return
                elif choice == "r":
                    break
                elif not choice:
                    path.with_suffix(".txt").write_text(prompt, encoding="utf-8")
                    with path.open("xb") as file:
                        file.write(audio)
                    break
    print("All ten samples saved. Run voice-samples.cmd --compare to check recognition locally.")


def compare(folder):
    paths = [folder / f"{i:02}.wav" for i in range(1, len(PROMPTS) + 1)]
    paths = [p for p in paths if p.exists() and p.with_suffix(".txt").exists()]
    if not paths:
        raise SystemExit("Record samples with voice-samples.cmd first.")
    model = load_asr()
    reviews = load_reviews(folder)
    rows = []
    for path in paths:
        reference = path.with_suffix(".txt").read_text(encoding="utf-8").strip()
        with closing(Session(model)) as session:
            playback(session, path)
            text, _ = session.finish()
        digest = sha256(path.read_bytes()).hexdigest()
        result = score(digest, reference, text, reviews)
        rows.append(dict(clip=path.name, sha256=digest, reference=reference, gigaam=text,
                         gigaam_errors=result["raw_errors"], **result))
        print(f"{path.name}  {result['meaning']}  {result['reason']}", flush=True)
    report = folder / "gigaam.json"
    report.write_text(json.dumps(rows, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"{len(rows)} clips. Details in {report}")
    print(f"GigaAM  {summary(rows)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compare", action="store_true", help="compare local GigaAM transcripts with the saved references")
    try:
        (compare if parser.parse_args().compare else collect)(FOLDER)
    except (KeyboardInterrupt, EOFError):
        print("\nStopped. Previously saved samples are safe.")
