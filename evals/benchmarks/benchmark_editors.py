"""Compare whole-message editors on fixed synthetic transcripts. Local by default."""

import argparse
import json
import platform
import random
from collections import Counter, defaultdict
from datetime import UTC, datetime
from hashlib import sha256
from math import ceil
from pathlib import Path
from statistics import median
from threading import Event
from time import perf_counter, sleep

from evals import ROOT
from evals.golden import cases

RUNS = ROOT / ".bench" / "editors"
PASS = {"corrected", "preserved"}
OUTCOMES = ("corrected", "preserved", "missed", "unexpected", "rejected", "timeout", "error")


def outcome(draft, expected, result, issue, alternatives=()):
    """Score only accepted replies. Fallback can be textually correct by accident."""
    if issue:
        if "timed out" in issue:
            return "timeout"
        return "rejected" if "rejected" in issue else "error"
    if result == draft:
        return "preserved" if draft == expected else "missed"
    return "corrected" if result == expected or (draft != expected and result in alternatives) else "unexpected"


def application(editor, recognition_ms):
    """Run the Python reference editor with a simulated recognition delay."""
    from evals.reference import editing, gemini, groq_editor, smart
    from evals.reference.chat_completion import PROVIDERS

    models = dict(editing.EDITORS, groq=PROVIDERS["groq"][2], gemini=gemini.MODEL)

    def edit(source):
        selected = editor
        start = perf_counter()
        if editor == "groq":
            groq_editor.client.preconnect(start, Event())
            sleep(recognition_ms / 1000)
            ready = perf_counter()
            draft = source
        else:
            ready = start
            draft = editing.clean(source) or source
            if editor == "local":
                selected = smart.message_editor(draft)
        result, issue = smart.polish_message(draft, selected, stopped=start,
                                             timeout=gemini.TIMEOUT if editor == "gemini" else 20)
        finished = perf_counter()
        elapsed = (finished - ready) * 1000
        total = (finished - start) * 1000 if editor == "groq" else recognition_ms + elapsed
        return {"model": models[selected], "draft": draft, "result": result, "issue": issue,
                "edit_ms": round(elapsed, 2), "stop_ms": round(total, 2)}
    return edit


def trials(rows, edit, repeat, seed):
    """An adapter sees only the source. Never feed references or earlier replies to a model."""
    rng = random.Random(seed)
    order = list(rows)
    for iteration in range(1, repeat + 1):
        rng.shuffle(order)
        for case in order:
            reply = edit(case["input"])
            status = outcome(reply["draft"], case["expected"], reply["result"], reply["issue"],
                             case.get("alternatives", ()))
            yield dict(id=case["id"], iteration=iteration, outcome=status, **reply)


def summary(rows):
    counts = Counter(r["outcome"] for r in rows)
    by_id = defaultdict(set)
    for r in rows:
        by_id[r["id"]].add((r["outcome"], r["result"]))
    exact = [r for r in rows if r["outcome"] in PASS]
    stop = sorted(r["stop_ms"] for r in rows)
    return dict(trials=len(rows), exact=len(exact), **{k: counts[k] for k in OUTCOMES},
                variable=sum(len(v) > 1 for v in by_id.values()),
                edit_p50=round(median(r["edit_ms"] for r in rows)),
                stop_p50=round(median(stop)), stop_p95=round(stop[ceil(.95 * len(stop)) - 1]),
                exact_1s=sum(r["stop_ms"] <= 1000 for r in exact))


def report(rows):
    print("  ".join(f"{key}={value}" for key, value in summary(rows).items()))
    for lang in sorted({r["id"].partition("-")[0] for r in rows}):
        group = [r for r in rows if r["id"].partition("-")[0] == lang]
        print(f"  {lang}  {sum(r['outcome'] in PASS for r in group)}/{len(group)} exact")


def compare(before, after):
    """Compare pass rates by case, even if the runs used different repeat counts."""
    for key in ("schema", "suite", "fixture", "recognition_ms"):
        if before[key] != after[key]:
            raise ValueError(f"Incompatible {key}. Rerun both editors with the same cases and timing.")

    def rates(run):
        if run.get("partial"):
            raise ValueError("Incomplete run. Resolve the provider error before comparing.")
        grouped = defaultdict(list)
        for r in run["rows"]:
            grouped[r["id"]].append(r["outcome"] in PASS)
        if not grouped or any(len(v) != run["repeat"] for v in grouped.values()):
            raise ValueError("Missing or duplicate observations")
        return {key: sum(v) / len(v) for key, v in grouped.items()}

    a, b = rates(before), rates(after)
    if a.keys() != b.keys():
        raise ValueError("Runs cover different cases")
    for run in (before, after):
        print(run["label"], run["editor"], run["created"])
        report(run["rows"])
    worse = sorted(key for key in a if b[key] < a[key])
    better = sorted(key for key in a if b[key] > a[key])
    print("Improved", *better)
    print("Regressed", *worse)
    return worse


def fingerprint(data):
    return sha256(json.dumps(data, sort_keys=True, ensure_ascii=False).encode()).hexdigest()[:16]


def runner_mib():
    """Snapshot all local llama-server working sets, including already loaded models."""
    import psutil
    sizes = [p.info["memory_info"].rss for p in psutil.process_iter(["name", "memory_info"])
             if p.info["name"] in ("llama-server", "llama-server.exe") and p.info["memory_info"]]
    return round(sum(sizes) / 2**20)


def run(args, edit=None):
    """Supply a callable for a new editor, or use one of Diktant's built-in paths."""
    rows = cases(args.suite)
    builtin = edit is None
    if builtin:
        edit = application(args.editor, args.recognition_ms)
    created = datetime.now(UTC).strftime("%Y%m%dT%H%M%S.%fZ")
    modules = ("editing", "smart", "revisions", "groq_editor", "gemini", "chat_completion")
    files = [ROOT / "evals" / "reference" / f"{name}.py" for name in modules]
    code = {path.stem: fingerprint(path.read_text(encoding="utf-8")) for path in [*files, Path(__file__)]}
    meta = {"schema": 1, "created": created, "editor": args.editor, "label": args.label, "suite": args.suite,
            "fixture": fingerprint(rows), "code": code, "seed": args.seed, "repeat": args.repeat,
            "recognition_ms": args.recognition_ms, "platform": platform.system(), "cpu": platform.processor()}
    RUNS.mkdir(parents=True, exist_ok=True)
    path = RUNS / f"{created}-{args.suite}-{args.editor}.json"
    results = []
    local = builtin and args.editor not in ("groq", "gemini")
    if local:
        meta["runner_mib_before"] = runner_mib()
    for r in trials(rows, edit, args.repeat, args.seed):
        results.append(r)
        print(f"{r['iteration']} {r['id']:18} {r['outcome']:11} {r['stop_ms']:7.0f} ms  {r['issue']}", flush=True)
        if builtin and not local and r["outcome"] == "error":
            print("Stopping cloud run after provider error. Partial results will be saved.")
            meta["partial"] = True
            break
    if local:
        meta["runner_mib_after"] = runner_mib()
    with path.open("x", encoding="utf-8") as f:
        json.dump(dict(meta, rows=results), f, ensure_ascii=False, indent=2)
    print(path)
    report(results)
    return int(any(r["outcome"] not in PASS for r in results))


def main():
    from evals.reference.editing import EDITORS
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--editor", choices=["local", *EDITORS, "groq", "gemini"], default="local",
                        help="local uses the Python reference router. groq and gemini send synthetic text to that provider.")
    parser.add_argument("--suite", choices=["development", "holdout", "audit", "revisions", "concise"],
                        default="development")
    parser.add_argument("--label", default="", help="Brief description of the change under test")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--recognition-ms", type=int, default=320, help="Simulated time from Stop to transcript")
    parser.add_argument("--compare", nargs=2, type=Path, metavar=("BEFORE", "AFTER"),
                        help="Compare saved runs offline and fail on any case regression")
    args = parser.parse_args()
    if args.repeat < 1 or args.recognition_ms < 0:
        parser.error("Use a positive repeat count and nonnegative recognition delay")
    if args.compare:
        try:
            return int(bool(compare(*(json.loads(p.read_text(encoding="utf-8")) for p in args.compare))))
        except (ValueError, KeyError, OSError) as exc:
            parser.error(str(exc))
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())
