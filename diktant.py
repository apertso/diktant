"""Diktant for Windows. Offline dictation with optional Groq or Gemini text editing."""

import argparse
import json
from contextlib import ExitStack
from http.client import HTTPException
from pathlib import Path
import sys
from time import perf_counter, process_time, sleep
import wave

import psutil
import sounddevice as sd

from editing import EDITORS, changed_number, clean, polish, review_notes, split_instruction
from smart import SmartEditor, message_editor, polish_message, polish_note, polish_with_gemini
from speech import FRAME_BYTES, FRAMES_PER_SECOND, LIMIT, RATE, SAMPLES, Session, load_asr


def microphone(session, device):
    import msvcrt

    with sd.RawInputStream(device=device, channels=1, samplerate=RATE, blocksize=SAMPLES,
                           dtype="int16", latency="low") as stream:
        print("Recording. Enter to stop, Esc to discard. Five-minute limit.", flush=True)
        overflow = False
        while session.count < LIMIT:
            data, lost = stream.read(SAMPLES)
            overflow |= lost
            session.add(bytes(data))
            if msvcrt.kbhit():
                key = msvcrt.getwch()
                if key == "\x1b":
                    print("\rDiscarded.                    ")
                    return None
                if key == "\r":
                    break
            if session.count % FRAMES_PER_SECOND == 0:
                seconds = session.count // FRAMES_PER_SECOND
                print(f"\rRecording  {seconds // 60:02}:{seconds % 60:02}", end="", flush=True)
        stopped = perf_counter()
    print()
    if overflow:
        print("Warning: some microphone samples were lost.")
    return stopped


def playback(session, path, realtime):
    with wave.open(str(path), "rb") as wav:
        if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (RATE, 1, 2):
            raise ValueError("Expected 16 kHz mono PCM16 WAV. See README.md for conversion.")
        if wav.getnframes() > LIMIT * SAMPLES:
            raise ValueError("The WAV is longer than five minutes.")
        start = perf_counter()
        while data := wav.readframes(SAMPLES):
            if realtime:
                delay = start + (session.count + 1) / FRAMES_PER_SECOND - perf_counter()
                if delay > 0:
                    sleep(delay)
            session.add(data.ljust(FRAME_BYTES, b"\0"))
    return perf_counter()


def timing(seconds):
    return f"{seconds:.3f} s  " + ("within 1 s" if seconds <= 1 else "over 1 s")


def show_polished(text, editor, *, stopped=None):
    draft = text if editor == "groq" else (clean(text) or text)
    editor = editor or message_editor(draft)
    if editor == "groq":
        name = "Qwen 3.8 27B (Groq)"
    elif editor == "gemini":
        name = "Gemini 3.5 Flash-Lite (Google)"
    else:
        name = f"local {EDITORS[editor]}"
    print(f"\nPolishing with {name} ...", flush=True)
    start = perf_counter()
    if editor == "gemini":
        result, notice, cloud_issue = polish_with_gemini(draft)
    else:
        result, notice = polish_message(draft, editor, stopped=stopped)
        cloud_issue = ""
    status = polish_note(notice, cloud_issue) or "Polished"
    finished = perf_counter()
    elapsed = f"{finished - start:.3f} s"
    if editor == "groq" and stopped is not None:
        elapsed = f"edit {elapsed}  |  after Stop {timing(finished - stopped)}"
    print(f"{status}  |  {elapsed}\n{result}")


def compare(text, fast_time, editor, *, instruction=False, label="C"):
    direction = None
    if instruction:
        editor = "qwen"
        try:
            text, direction = split_instruction(text)
        except ValueError as exc:
            print(f"\n{exc}\n{text}")
            return
    print(f"\n{label}   Editing with local {EDITORS[editor]} ...", flush=True)
    start = perf_counter()
    try:
        if direction:
            result = polish(text, editor, instruction=direction)
        else:
            result = polish(clean(text) or text, editor)
    except (RuntimeError, OSError, HTTPException, KeyError, ValueError) as error:
        print(f"Rewrite unavailable ({error}). Original:\n{text}")
        return
    elapsed = perf_counter() - start
    notes = review_notes(text, result)
    if "numbers changed" in notes:
        print(f"Rewrite withheld because numbers changed ({changed_number(text, result)}). Original:\n{text}")
    else:
        print(result)
    print(f"\n    Edit only {elapsed:.3f} s  |  fast result + edit {timing(fast_time + elapsed)}")
    if notes and "numbers changed" not in notes:
        print("    Check this edit: " + " / ".join(notes))


def run_once(model, options, path=None):
    batch = path is not None and not options.realtime
    with ExitStack() as stack:
        smart = None
        if options.mode == "smart":
            smart = SmartEditor(options.editor)
            stack.callback(smart.close)
        session = Session(model, smart.add if smart else None)
        stack.callback(session.close)
        start, cpu = perf_counter(), process_time()
        if path:
            print(f"\n{path.name}  |  {'batch' if batch else 'real-time replay'}", flush=True)
            stopped = playback(session, path, options.realtime)
        else:
            stopped = microphone(session, options.device)
            if stopped is None:
                return None
        if smart:
            smart.stopped.set()
        text, inference = session.finish()
        baseline = start if batch else stopped
        asr_time = perf_counter() - baseline
        if not text:
            print("No speech recognized. Try speaking closer to the microphone.")
            return None
        cleaned = text if options.mode == "groq" else (clean(text) or text)
        ready = perf_counter()
        fast_time = ready - baseline
        load = 100 * (process_time() - cpu) / ((ready - start) * (psutil.cpu_count() or 1))
        memory = psutil.Process().memory_info()
        label = "file processing" if batch else "after stop"
        if smart:
            result, status = smart.finish(text, stopped + 0.90)
            print(f"\nSmart  |  {timing(perf_counter() - baseline)} {label}  |  {status}\n{result}")
        elif options.mode == "instant":
            print(f"\nInstant  |  {timing(fast_time)} {label}\n{cleaned}")
        elif options.mode == "compare":
            print(f"\nA   GigaAM v4  |  {timing(asr_time)}\n{text}")
            print(f"\nB   Fast cleanup  |  {timing(fast_time)}\n{cleaned}")
        else:
            print(f"\nDraft  |  {timing(fast_time)} {label}\n{cleaned}", flush=True)
    if options.mode == "compare":
        print(f"\n    A/B times are {label}. Audio {session.count / FRAMES_PER_SECOND:.2f} s"
              f"  |  ASR work {inference:.3f} s  |  {len(session.jobs)} segments"
              f"  |  {session.forced} forced cuts")
        print(f"    Diktant CPU avg {load:.1f}%  |  RAM {memory.rss / 2**20:.0f} MiB"
              f"  |  process peak {getattr(memory, 'peak_wset', memory.rss) / 2**20:.0f} MiB",
              flush=True)
        compare(text, fast_time, options.editor)
    elif options.mode in ("polished", "gemini", "groq"):
        show_polished(text, options.message_editor, stopped=stopped)
    elif options.mode == "instruction":
        compare(text, fast_time, options.editor, instruction=True, label="Instruction")
    return text, fast_time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--status", action="store_true", help="check desktop readiness and audio saving")
    modes.add_argument("--history", nargs="?", const=1, type=int, metavar="N",
                       help="read the latest N desktop dictations as JSON (default 1, maximum 40)")
    modes.add_argument("--devices", action="store_true", help="list input devices without recording")
    modes.add_argument("--setup", action="store_true", help="download and verify the ASR model")
    modes.add_argument("--wav", nargs="+", type=Path, help="benchmark 16 kHz mono PCM16 WAV files")
    parser.add_argument("--device", type=int, help="microphone number from --devices")
    parser.add_argument("--editor", choices=EDITORS, help="override editor for Smart, Polished and comparison")
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--mode", choices=["instant", "smart", "polished", "gemini", "groq", "instruction"],
                        default="smart", help="default smart. Gemini and Groq send text after Stop.")
    output.add_argument("--compare", action="store_const", const="compare", dest="mode",
                        help="show original, fast cleanup and full local edit")
    parser.add_argument("--realtime", action="store_true", help="feed WAVs at microphone speed")
    options = parser.parse_args()
    if options.status:
        from desktop.history import read_status

        print(json.dumps(read_status(), indent=2))
        return
    if options.history is not None:
        if not 1 <= options.history <= 40:
            parser.error("--history expects a count from 1 to 40")
        from desktop.history import read_history

        print(json.dumps(read_history(options.history), ensure_ascii=False, indent=2))
        return
    cloud = options.mode in ("groq", "gemini")
    if cloud and options.editor:
        parser.error(f"--editor selects local models only. Omit it for --mode {options.mode}.")
    options.message_editor = options.mode if cloud else options.editor
    options.editor = options.editor or "lfm3"
    if options.realtime and not options.wav:
        parser.error("--realtime needs --wav")
    if options.devices:
        for index, device in enumerate(sd.query_devices()):
            if device["max_input_channels"]:
                marker = "*" if index == sd.default.device[0] else " "
                print(f"{marker} {index:2}  {device['name']}  ({sd.query_hostapis(device['hostapi'])['name']})")
        return
    print(f"Diktant  /  {options.mode.capitalize()}  /  Russian + English  /  GigaAM v4 INT8", flush=True)
    if options.mode == "instruction":
        print("Speak your draft, then 'instruction' or 'инструкция', then your editing request.")
    elif cloud:
        provider = "Google" if options.mode == "gemini" else "Groq"
        content = "cleaned text" if options.mode == "gemini" else "the original transcript"
        print(f"Sending {content} to {provider} after Stop. Audio stays local. API charges may apply.")
    start = perf_counter()
    try:
        model = load_asr(download=options.setup)
    except Exception as error:
        print(f"GigaAM failed to start: {error}\nRun diktant.cmd --setup while online.", file=sys.stderr)
        return 1
    print(f"Model ready in {perf_counter() - start:.2f} s. Startup is excluded from recording times.")
    if options.setup:
        return
    if options.wav:
        for path in options.wav:
            run_once(model, options, path)
        return
    if sys.platform != "win32":
        parser.error("Live controls require Windows. Use --wav for file tests.")
    sd.check_input_settings(device=options.device, channels=1, dtype="int16", samplerate=RATE)
    print(f"Input: {sd.query_devices(options.device, 'input')['name']}")
    previous = None
    while True:
        extra = "  |  P polish  |  I apply spoken instruction  |  R original" if previous else ""
        key = input(f"\nEnter to record{extra}  |  Q then Enter to quit  > ").strip().lower()
        if key in ("q", "й"):
            return
        if key in ("p", "з") and previous:
            show_polished(previous[0], options.message_editor)
        elif key in ("i", "ш") and previous:
            compare(*previous, options.editor, instruction=True, label="Instruction")
        elif key in ("r", "к") and previous:
            print(previous[0])
        elif not key:
            previous = run_once(model, options)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (KeyboardInterrupt, EOFError):
        print("\nStopped.")
    except sd.PortAudioError as error:
        sys.exit(f"Microphone unavailable: {error}\nUse --devices and --device NUMBER.")
    except (OSError, wave.Error, ValueError) as error:
        sys.exit(str(error))
