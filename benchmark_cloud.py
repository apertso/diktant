"""Compare Groq and Cerebras on Diktant's synthetic audio fixtures only."""

import argparse
from contextlib import closing
from http.client import HTTPException, HTTPSConnection
import json
import os
from pathlib import Path
from statistics import median
from time import perf_counter, sleep

from chat_completion import PROVIDERS, ProviderError, complete
from editing import clean
from gemini import _INSTRUCTIONS
from golden import DATA, cases, matches
from smart import edit_issue, polish_message


OUT = Path(__file__).resolve().parent / ".bench"
TIMINGS = OUT / "synthetic-stop.json"


def prepare():
    """Measure the common Stop-to-draft stage once at microphone speed."""
    from diktant import playback
    from speech import Session, load_asr

    model = load_asr()
    timings = {}
    for case in cases("audio"):
        key = case["id"]
        with closing(Session(model)) as session:
            stopped = playback(session, DATA / "audio" / (key + ".wav"), True)
            raw, _ = session.finish()
            draft = clean(raw) or raw
            elapsed = perf_counter() - stopped
        if not any(matches(case[field], draft) for field in ("expected", "allowed") if field in case):
            raise ValueError(f"{key} did not match a synthetic reference")
        timings[key] = {"seconds": elapsed, "draft": draft}
        print(f"{key:16} {elapsed:.3f}s", flush=True)
    OUT.mkdir(exist_ok=True)
    TIMINGS.write_text(json.dumps(timings, ensure_ascii=False, indent=2), encoding="utf-8")
    return timings


def fixtures():
    timings = json.loads(TIMINGS.read_text(encoding="utf-8"))
    for case in cases("audio"):
        row = timings[case["id"]]
        if not any(matches(case[field], row["draft"]) for field in ("expected", "allowed") if field in case):
            raise ValueError(f"{case['id']} does not match the synthetic reference")
        yield case["id"], row


def request(conn, provider, key, draft):
    return complete(conn, provider, key, draft, _INSTRUCTIONS)


def measure(connections, provider, key, row):
    draft = row["draft"]
    start = perf_counter()
    if provider not in connections:
        connections[provider] = HTTPSConnection(PROVIDERS[provider][0], timeout=8)
    try:
        candidate = request(connections[provider], provider, key, draft)
        result = clean(candidate)
        issue = edit_issue(draft, candidate) or edit_issue(draft, result, whole=True)
    except TimeoutError:
        connections.pop(provider).close()
        issue = "timeout"
    seconds = perf_counter() - start
    if seconds > 8:
        issue = "timeout"
    local_issue = ""
    if issue:
        result, local_issue = polish_message(draft, timeout=20 - seconds)
    return {
        "draft_s": row["seconds"],
        "api_and_checks_s": seconds,
        "stop_to_check_s": row["seconds"] + seconds,
        "stop_to_result_s": row["seconds"] + (perf_counter() - start),
        "rejected": issue,
        "local_issue": local_issue,
        "changed": result != draft,
        "reference_match": matches(draft, result),
    }


def report(name, rows):
    if not rows:
        return
    times = [r["stop_to_result_s"] for r in rows.values()]
    accepted = [r for r in rows.values() if not r["rejected"]]
    print(f"{name}  {len(rows)} replies  |  {len(accepted)} passed checks  |  "
          f"{sum(r['stop_to_check_s'] <= 1 for r in accepted)} accepted within 1 s  |  "
          f"including local fallback median {median(times):.3f}s  max {max(times):.3f}s", flush=True)


def benchmark(keys, samples, reuse=False):
    # Alternate which provider goes first. Space requests outside the measured
    # interval so a replay can run on a 10 requests/minute account.
    rows = {p: {} for p in keys}
    active = dict(keys)
    connections = {}
    next_start = {}
    try:
        for i, (clip, row) in enumerate(samples):
            for name in list(active)[::(-1 if i % 2 else 1)]:
                sleep(max(0, next_start.get(name, 0) - perf_counter()))
                next_start[name] = perf_counter() + 6.1
                try:
                    data = measure(connections, name, active[name], row)
                except (OSError, HTTPException, ProviderError, ValueError) as exc:
                    error = str(exc) if isinstance(exc, ProviderError) else type(exc).__name__
                    print(f"{name} {clip} stopped after {error}", flush=True)
                    del active[name]
                    continue
                finally:
                    if name in connections and (not reuse or name not in active):
                        connections.pop(name).close()
                rows[name][clip] = data
                print(f"{name:9} {clip:16} {data['stop_to_check_s']:.3f}s  "
                      f"{data['rejected'] or 'accepted'}  total {data['stop_to_result_s']:.3f}s", flush=True)
            if not active:
                break
    finally:
        for conn in connections.values():
            conn.close()
    for name, results in rows.items():
        report(name, results)
    return rows


def prompt_for_keys(names):
    """Keep these keys in the benchmark process only."""
    from PySide6.QtWidgets import QApplication, QDialog, QDialogButtonBox, QFormLayout, QLabel, QLineEdit
    from desktop.home import apply_style

    app = QApplication.instance() or QApplication([])
    apply_style(app)
    window = QDialog()
    window.setWindowTitle("Diktant · Cloud benchmark")
    window.setStyleSheet("QDialog {background: #fdfefd;}")
    window.setMinimumWidth(440)
    form = QFormLayout(window)
    form.setSpacing(12)
    form.addRow(QLabel("Only synthetic text will be sent. API charges may apply.\n"
                       "Keys stay in memory for this run. Leave a field blank to skip it."))
    fields = {}
    for name in names:
        field = QLineEdit()
        field.setEchoMode(QLineEdit.Password)
        field.setPlaceholderText("Paste API key")
        form.addRow(name.title(), field)
        fields[name] = field
    buttons = QDialogButtonBox(QDialogButtonBox.Ok | QDialogButtonBox.Cancel)
    run = buttons.button(QDialogButtonBox.Ok)
    run.setText("Run benchmark")
    run.setObjectName("primary")
    buttons.accepted.connect(window.accept)
    buttons.rejected.connect(window.reject)
    form.addRow(buttons)
    if window.exec() != QDialog.Accepted:
        return {}
    return {name: field.text().strip() for name, field in fields.items() if field.text().strip()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare", action="store_true", help="replay synthetic audio locally and exit")
    parser.add_argument("--provider", choices=PROVIDERS, help="test just one provider")
    parser.add_argument("--prompt", action="store_true", help="enter temporary keys in a masked Windows dialog")
    parser.add_argument("--reuse", action="store_true", help="keep HTTPS connections open between requests")
    args = parser.parse_args()
    if args.prepare:
        prepare()
        return 0
    names = [args.provider] if args.provider else list(PROVIDERS)
    if args.prompt:
        keys = prompt_for_keys(names)
    else:
        keys = {p: os.environ.get(p.upper() + "_API_KEY", "").strip() for p in names}
        keys = {p: key for p, key in keys.items() if key}
    for name in names:
        if name not in keys:
            print(f"Skipping {name} · no key provided", flush=True)
    if not keys:
        return 1
    if not TIMINGS.is_file():
        prepare()
    samples = list(fixtures())
    rows = benchmark(keys, samples, args.reuse)
    for name, results in rows.items():
        if results:
            mode = "reuse" if args.reuse else "fresh"
            out = OUT / f"{name}-{mode}.json"
            out.write_text(json.dumps(results, indent=2), encoding="utf-8")
    return int(any(len(results) != len(samples) for results in rows.values()))


if __name__ == "__main__":
    raise SystemExit(main())
