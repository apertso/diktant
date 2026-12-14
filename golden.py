"""Replay fixed dictation cases without a microphone or a network service."""

import argparse
from collections import Counter
from contextlib import ExitStack
from http.client import HTTPConnection, HTTPException
import json
from pathlib import Path
import re
from statistics import median
import subprocess
from time import perf_counter

from editing import _murmur_prompt, clean, polish
from smart import SmartEditor, polish_message, safe_edit

DATA = Path(__file__).resolve().parent / "golden"


def cases(name):
    rows = json.loads((DATA / (name + ".json")).read_text(encoding="utf-8"))
    keys = [row["id"] if isinstance(row, dict) else row[0] for row in rows]
    if not keys or len(keys) != len(set(keys)):
        raise ValueError(f"{name} requires nonempty cases with unique IDs")
    return rows


def tokens(text):
    return re.findall(r"[^\W_]+", text.casefold().replace("ё", "е"))


def errors(expected, actual):
    """Word insertions, deletions and substitutions against the spoken script."""
    row = list(range(len(actual) + 1))
    for i, word in enumerate(expected, 1):
        prev, row = row, [i]
        for j, other in enumerate(actual, 1):
            row.append(min(row[-1] + 1, prev[j] + 1, prev[j-1] + (word != other)))
    return row[-1]


def matches(reference, result):
    # Allow punctuation/case variation, but keep questions, paragraph and list breaks.
    return (reference.endswith("?") == result.endswith("?")
            and [tokens(s) for s in reference.splitlines()] == [tokens(s) for s in result.splitlines()])


def check_text():
    failures = 0
    for name, function in (("text", clean), ("guards", safe_edit)):
        rows = cases(name)
        passed = 0
        for key, *args, expected in rows:
            actual = function(*args)
            if actual == expected:
                passed += 1
            else:
                print(f"FAIL {key}  expected {expected!r}  got {actual!r}")
        failures += len(rows) - passed
        print(f"{name}  {passed}/{len(rows)}")
    return failures


def check_audio(realtime, recognizer="gigaam"):
    from diktant import playback
    from speech import Session, load_asr

    rows = cases("audio")
    print(f"Recognizer  {recognizer} INT8")
    model = load_asr(recognizer=recognizer)
    word_errors = words = exact = allowed = failed = 0
    times = []
    for case in rows:
        key = case["id"]
        path = DATA / "audio" / (key + ".wav")
        with ExitStack() as stack:
            smart = None
            if realtime:
                smart = SmartEditor("lfm3")
                stack.callback(smart.close)
            session = Session(model, smart.add if smart else None)
            stack.callback(session.close)
            started = perf_counter()
            stopped = playback(session, path, realtime)
            if smart:
                smart.stopped.set()
            raw, _ = session.finish()
            result = clean(raw) or raw
            status = ""
            if smart:
                result, status = smart.finish(raw, stopped + 0.90)
            elapsed = perf_counter() - (stopped if realtime else started)
        times.append(elapsed)
        reference = tokens(case["spoken"])
        count = errors(reference, tokens(raw))
        word_errors += count
        words += len(reference)
        if smart and smart.error:
            label = "FAIL"
            failed += 1
        elif matches(case["expected"], result):
            label = "PASS"
            exact += 1
        elif "allowed" in case and matches(case["allowed"], result):
            label = "VARIANT"
            allowed += 1
        else:
            failed += 1
            label = "FAIL"
        print(f"{label:7} {key:16} {elapsed:.3f}s  raw errors {count}/{len(reference)}  {status}".rstrip())
        if label != "PASS":
            print(f"  expected {case['expected']!r}\n  raw      {raw!r}\n  returned {result!r}")
    print(f"audio  {exact} matched, {allowed} allowed variant, {failed} failed"
          f"  |  raw word error rate {word_errors}/{words} ({word_errors/words:.1%})")
    if realtime:
        print(f"after Stop  {sum(t <= 1 for t in times)}/{len(times)} within 1 s"
              f"  |  median {median(times):.3f}s  |  maximum {max(times):.3f}s")
        if max(times) > 1:
            print("FAIL  Stop latency exceeded one second.")
            failed += 1
    else:
        print(f"batch processing  {sum(times):.2f}s total, excluding startup")
    return failed


def llama_completion(port, text):
    """Optional loopback llama-server, e.g. via USB. Only receives test phrases."""
    body = {"prompt": _murmur_prompt(text, "lfm3"), "temperature": 0, "n_predict": 128,
            "stop": ["<|im_end|>"], "stream": False}
    conn = HTTPConnection("127.0.0.1", port, timeout=60)
    try:
        conn.request("POST", "/completion", json.dumps(body), {"Content-Type": "application/json"})
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"llama-server returned HTTP {response.status}")
        data = json.load(response)
        result = data["content"].strip()
        if not result or data.get("stop_type") == "limit" or data.get("truncated"):
            raise RuntimeError("Empty or truncated test result")
        return result
    finally:
        conn.close()


def check_editor(port):
    def run(text):
        return llama_completion(port, text) if port else polish(text, "lfm3")

    print(f"Editor  {'llama-server on loopback port ' + str(port) if port else 'local Murmur LFM3 via Ollama'}")
    started = perf_counter()
    run("Привет, как дела?")
    print(f"Warm-up  {perf_counter() - started:.2f}s")
    failed = rejected = 0
    times = []
    for case in cases("editor"):
        draft = clean(case["input"])
        started = perf_counter()
        candidate = run(draft)
        elapsed = perf_counter() - started
        times.append(elapsed)
        safe = safe_edit(draft, candidate)
        result = clean(candidate) if safe else draft
        ok = matches(case["expected"], result)
        failed += int(not ok)
        rejected += int(not safe)
        action = "blocked" if not safe else "unchanged" if result == draft else "changed"
        print(f"{'PASS' if ok else 'FAIL'}  {case['id']:16} {elapsed:.3f}s  {action}")
        if not ok or not safe:
            print(f"  expected {case['expected']!r}\n  candidate {candidate!r}\n  returned  {result!r}")
    print(f"editor  {len(times)-failed}/{len(times)} after checks  |  {rejected} blocked"
          f"  |  median {median(times):.3f}s  |  {sum(t <= 1 for t in times)}/{len(times)} within 1 s")
    return failed


def check_revisions():
    """Run the same whole-message path as On-device AI on fixed transcripts."""
    counts = Counter()
    times = []
    failed = 0
    for row in cases("revisions"):
        start = perf_counter()
        draft = clean(row["input"]) or row["input"]
        result, issue = polish_message(draft)
        times.append(perf_counter() - start)
        if issue:
            action = "timeout" if "timed out" in issue else "rejected" if "rejected" in issue else "unavailable"
        elif result == draft:
            action = "unchanged"
        else:
            action = "corrected" if result == row["expected"] else "unexpected edit"
        counts[action] += 1
        ok = not issue and result == row["expected"]
        failed += int(not ok)
        print(f"{'PASS' if ok else 'FAIL'}  {row['id']:16} {times[-1]:.3f}s  {action}")
        if not ok:
            print(f"  expected {row['expected']!r}\n  returned {result!r}  {issue}")
    print("  |  ".join(f"{counts[k]} {k}" for k in
                      ("corrected", "unchanged", "rejected", "timeout", "unavailable", "unexpected edit")))
    print(f"Editing only  |  median {median(times):.3f}s  |  {sum(t <= 1 for t in times)}/{len(times)} within 1 s")
    return failed


def check_android():
    """Temporarily forward one port on an already authorized USB device."""
    def adb(*args):
        run = subprocess.run(["adb", "-d", "forward", *args], capture_output=True, text=True)
        if run.returncode:
            raise RuntimeError(run.stderr.strip() or "ADB forwarding failed")
        return run.stdout.strip()

    port = adb("tcp:0", "tcp:8080")
    if not port.isdecimal() or not 1 <= int(port) <= 65535:
        raise RuntimeError("ADB did not assign a valid local port")
    try:
        return check_editor(int(port))
    finally:
        adb("--remove", "tcp:" + port)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--text-only", action="store_true", help="run rules and guards without models")
    mode.add_argument("--audio-only", action="store_true", help="run offline speech recognition and rules")
    mode.add_argument("--editor-only", action="store_true", help="time the six fixed editor cases")
    mode.add_argument("--revisions", action="store_true", help="check On-device AI self-corrections and controls")
    mode.add_argument("--realtime", action="store_true", help="run audio at recording speed with Smart and LFM3")
    mode.add_argument("--parakeet", action="store_true", help="compare cached Parakeet v3 on the same batch audio")
    mode.add_argument("--android", action="store_true", help="time the editor via USB and an Android llama-server on port 8080")
    mode.add_argument("--llama-port", type=int, help="run editor cases on a loopback llama-server running Murmur LFM3")
    args = parser.parse_args()
    if args.android:
        return int(bool(check_android()))
    if args.revisions:
        return int(bool(check_revisions()))
    if args.llama_port is not None and not 1 <= args.llama_port <= 65535:
        parser.error("port must be between 1 and 65535")
    if args.editor_only or args.llama_port:
        return int(bool(check_editor(args.llama_port)))
    if args.audio_only or args.realtime or args.parakeet:
        return int(bool(check_audio(args.realtime, "parakeet" if args.parakeet else "gigaam")))
    failures = check_text()
    if not args.text_only:
        failures += check_audio(False)
        failures += check_editor(None)
    return int(bool(failures))


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, HTTPException, RuntimeError, ValueError) as error:
        print(f"Benchmark could not finish ({error}). See README.md for local setup.")
        raise SystemExit(2)
