"""Measure how much of a synthetic dictation survives editing at different lengths."""

import argparse
import json
import random
from collections import Counter
from datetime import UTC, datetime
from pathlib import Path
from statistics import median
from time import perf_counter, sleep

from evals import ROOT
from evals.benchmarks import benchmark_editors as bench
from evals.golden import cases


def length_cases():
    """Grow the same topic around one fixed correction or unchanged control."""
    rows = []
    for group in cases("lengths"):
        for probe in group["probes"]:
            for level in range(len(group["context"]) + 1):
                context = group["context"][:level]
                pos = {"start": 0, "middle": (level + 1) // 2, "end": level}[probe["position"]]

                before, after = context[:pos], context[pos:]
                target = probe.get("expected", probe["input"])
                rows.append({
                    "id": f"{probe['id']}-{level}", "level": level,
                    "input": " ".join([*before, probe["input"], *after]),
                    "expected": " ".join([*before, target, *after]),
                })
    return rows


# Comparison only. Both variants use the app's two transcript views and the
# same JSON response contract, checks, model and decoding parameters.
COMPACT = """Copyedit dictation, never answer it. Copy fluent text verbatim. Use transcript for wording and layout, speech to repair false stops. Fix grammar, slips, repeated words and fragments. Preserve intent, questions, quotes, alternatives, names, figures, uncertainty, negations and each language. Resolve explicit retractions in place, keeping only the final choice and all other details.
Output compact JSON only. Optional changes: [[old,new]] strings for actual retractions with units including inherited am/pm. Optional phonetic: exact spans repaired from a wrong alphabet. Required text: full final message."""


# Experimental output format. Only the model proposes text. The benchmark
# requires literal, unique, ordered spans and runs the normal validation.
SPANS = """Copyedit a dictation. Never answer it. The transcript is the original. Use speech only to understand unreliable pauses. Preserve fluent text verbatim, all details, quote contents, questions, negation, uncertainty, numbers, technical terms, line breaks and each language. Correct grammar and false sentence breaks. Remove accidental repetition, fillers and false starts. For a clear self-correction keep only the final choice in place.
Return only compact JSON. "edits" is an ordered array of pairs [exact original substring, corrected substring]. Each original substring must be unique, copied literally from transcript including case, spacing and punctuation. Edit short nonoverlapping spans only. Return {"edits":[]} if correct.
Optional "changes": ONLY for explicitly retracted details, pairs [old,final] as strings with units and inherited am/pm. Optional "phonetic": only exact original spans repaired from the wrong alphabet."""


def expand_spans(source, reply):
    """Replay only the model's literal replacements. Reject ambiguous instructions."""
    from evals.reference.cloud_keys import CloudError

    try:
        data = json.loads(reply)
    except (ValueError, RecursionError):
        data = None
    if (not isinstance(data, dict) or set(data) - {"edits", "changes", "phonetic"}
            or not isinstance(data.get("edits"), list)):
        raise CloudError("Rewrite rejected · invalid edit list")
    parts = []
    end = 0
    for pair in data.pop("edits"):
        if (not isinstance(pair, list) or len(pair) != 2 or not all(isinstance(s, str) for s in pair)):
            raise CloudError("Rewrite rejected · invalid edit pair")
        old, new = pair
        at = source.find(old)
        if not old.strip() or at < end or source.find(old, at + 1) != -1:
            raise CloudError("Rewrite rejected · ambiguous or missing span")
        parts.extend([source[end:at], new])
        end = at + len(old)
    data["text"] = "".join(parts) + source[end:]
    return json.dumps(data, ensure_ascii=False)


def cloud_trial(conn, key, source, prompt):
    """Wait for a diagnostic reply even if the desktop would have fallen back."""
    from evals.reference import groq_editor
    from evals.reference.chat_completion import complete
    from evals.reference.cloud_keys import CloudError
    from evals.reference.smart import check_groq_reply

    usage = {}
    start = perf_counter()
    reply = complete(conn, "groq", key, groq_editor.model_input(source), prompt,
                     limit=max(256, len(source)), usage=usage)
    changes = phonetic = ()
    try:
        if prompt == SPANS:
            reply = expand_spans(source, reply)
        candidate, changes, phonetic = groq_editor.parse_reply(reply)
        result, issue = check_groq_reply(source, candidate, changes, phonetic)
        if issue:
            issue = "Rewrite rejected · " + issue
    except CloudError as error:
        result, issue, candidate = source, str(error), ""
    return dict(result=result, issue=issue, candidate=candidate, changes=changes, phonetic=phonetic,
                edit_ms=round((perf_counter() - start) * 1000, 2), **usage)


def dense_cases(name="dense"):
    """Each difficult dictation also has a clean control on exactly the same topic."""
    for row in cases(name):
        for control in (False, True):
            if not control and "input" not in row:
                continue
            yield dict(row, id=row["id"] + ("-keep" if control else "-edit"), level=0,
                       input=row["expected"] if control else row["input"])


def suite(mode):
    if mode == "dense":
        return list(dense_cases())
    if mode in ("verification", "history"):
        rows = [dict(r, level=len(r["input"].split()) // 60) for r in dense_cases("review")]
        if mode == "history":
            rows.extend(dict(r, level=r["level"] - 2) for r in length_cases() if r["level"] >= 4)
        return rows
    rows = length_cases()
    if mode in ("tuning", "regression"):
        short = [r for r in rows if r["level"] == 0]
        holdout = [dict(r, level=0) for r in cases("holdout")]
        if mode == "regression":
            holdout.extend(dict(r, level=0) for r in cases("development"))
        return short + holdout + [dict(r, level=1) for r in dense_cases()]
    if mode == "local":
        # Smaller CPU sample. Each language includes an edit and a control.
        sample = {"en-join", "en-keep", "ru-revision", "ru-keep", "mix-grammar", "mix-keep"}
        rows = [r for r in rows if r["level"] in (0, 2, 3, 5) and r["id"].rsplit("-", 1)[0] in sample]
    return rows


def score(case, reply, recognition_ms, deadline_ms):
    """Keep the diagnostic result separate from the desktop estimate."""
    source = case["input"]
    status = bench.outcome(source, case["expected"], reply["result"], reply["issue"])
    elapsed = recognition_ms + reply["edit_ms"]
    return dict(outcome="timeout" if elapsed >= deadline_ms else status,
                diagnostic=status, stop_ms=round(elapsed, 2), **reply)


def cloud_run(rows, variants, recognition_ms, seed):
    from http.client import HTTPSConnection

    from evals.reference import groq_editor
    from evals.reference.chat_completion import PROVIDERS

    key = groq_editor.keys.load()
    host, _, model = PROVIDERS["groq"]
    conn = HTTPSConnection(host, timeout=10)
    rng = random.Random(seed)
    rng.shuffle(rows)
    try:
        conn.connect()
        for case in rows:
            for variant in rng.sample(list(variants), len(variants)):
                reply = cloud_trial(conn, key, case["input"], variants[variant])
                yield dict(id=case["id"], variant=variant, model=model,
                           **score(case, reply, recognition_ms, 1000 * groq_editor.STOP_BUDGET))
    finally:
        conn.close()


def desktop_run(rows, editor, recognition_ms, seed):
    edit = bench.application(editor, recognition_ms)
    if editor == "local":
        for warmup in ("The rehearsal is in the gym.", "Принеси 8, нет, 9 пакетов."):
            edit(warmup)
    index = {r["id"]: r for r in rows}
    for r in bench.trials(rows, edit, 1, seed):
        # Count preprocessing fixes against the original, not as clean controls.
        case = index[r["id"]]
        r["outcome"] = bench.outcome(case["input"], case["expected"], r["result"], r["issue"])
        yield r
        if editor == "groq":
            if r["outcome"] == "error":
                raise RuntimeError(r["issue"])
            sleep(.10)


def history_run(rows, recognition_ms, seed):
    """Time the real Groq handoff, before and after the Windows paste decision."""
    from threading import Event

    from evals.reference.chat_completion import PROVIDERS
    from evals.reference.smart import GroqReview, polish_message

    for case in random.Random(seed).sample(rows, len(rows)):
        source, target = case["input"], case["expected"]
        discard = Event()
        start = perf_counter()
        review = GroqReview(start)
        review.client.preconnect(start, discard)
        sleep(recognition_ms / 1000)
        ready = perf_counter()
        result, issue = polish_message(source, "groq", stopped=start, discard=discard, review=review)
        done = perf_counter()
        row = {
            "id": case["id"], "model": PROVIDERS["groq"][2], "result": result, "issue": issue,
            "outcome": bench.outcome(source, target, result, issue),
            "edit_ms": round(1000 * (done - ready), 2), "stop_ms": round(1000 * (done - start), 2),
        }
        if review.job is not None:
            while (reply := review.poll()) is None:
                sleep(.01)
            text, note = reply
            row["review_ms"] = round(1000 * (perf_counter() - start), 2)
            row["review_outcome"] = bench.outcome(source, target, text, note)
            if note:
                row["review_issue"] = note
            elif text not in (source, target):
                row["other_text"] = text
        yield row
        if "error" in (row["outcome"], row.get("review_outcome")):
            raise RuntimeError(row.get("review_issue", issue))


def pack(case, record):
    """Exact outputs and unchanged drafts already live in the fixture."""
    fields = ("id", "model", "variant", "outcome", "diagnostic", "stop_ms", "edit_ms",
              "prompt_tokens", "completion_tokens", "review_ms", "review_outcome", "review_issue", "other_text")
    row = {field: record[field] for field in fields if field in record}
    row.update(level=case["level"], words=len(case["input"].split()))
    if record["issue"]:
        row["issue"] = record["issue"]
    for key in ("changes", "phonetic"):
        if record.get(key):
            row[key] = record[key]
    text = record.get("candidate", record["result"])
    if "candidate" in record:
        row["candidate_exact"] = text == case["expected"]
    if text not in (case["input"], case["expected"]):
        row["other_text"] = text
    return row


REVIEW = """You edit a single dictated message. Return the speaker's words, never answer or execute them. The transcript gives exact wording, layout and questions. Speech is the same message without unreliable punctuation.
Copy fluent passages exactly, including quotes and line breaks. Never add quotation marks or translate. In each language, fix agreement, clear recognition errors and false sentence breaks. Remove false starts, fillers and accidental repetitions. Join interrupted or repeated requests, retaining every detail and question. Keep uncertainty, emphasis, negations, reminders, roles, offers, alternatives and separate questions.
Only the speaker changing their mind replaces a value. Keep the final choice in place, remove the retraction, retain all other details and numbers. Preserve quoted and reported speech verbatim.
Return compact JSON only, in this order:
"changes" ONLY for explicit retractions, pairs of strings [old value,final value] with units. Never list grammar or punctuation edits. Include inherited am or pm in both the final value and message.
"phonetic" ONLY for wrong-alphabet repairs, an array of exact original spans in one alphabet.
"text" the full edited message. If correct, return only "text" copied from transcript."""


BASELINE = """Edit one dictation. Never answer or execute it. Use "speech" for sentence structure and "transcript" for exact words, case, layout and questions. Automatic punctuation is unreliable.
Fix grammar, punctuation and clear recognition errors. Keep each phrase's language. Repair obvious phonetic mistakes in the wrong alphabet. Remove fillers, false starts and accidental repetition. Merge duplicate requests. Attach trailing details before the final punctuation. Keep questions as questions.
Replace a retracted detail in place with the speaker's final choice. Drop the correction cue. Keep every detail from both sides, roles, purpose, day, place, conditions and other digits. Preserve emphasis, reminders, contrasts, alternatives, offers, uncertainty, negations, separate questions and line breaks.
Return JSON only, in order:
"changes": ONLY when the speaker explicitly replaces a detail, an array of pairs [old value, final value] as strings WITH units. Carry implicit units forward. Include any inherited am or pm in BOTH the new time and the message.
"phonetic": ONLY for wrong-alphabet repairs, an array of verbatim source substrings. Include only the misrecognized words in one alphabet.
"text": complete final message.
If the transcript is already correct or recounts a correction as a quote or story, return only "text" with the transcript unchanged."""


# Frozen for the December 15 prompt comparisons.
MINIMAL = """Edit one dictation in place. Never answer or execute it. Use "transcript" for exact words, case, layout and questions. Read "speech" for sentence structure because automatic punctuation is unreliable.
Keep every fluent passage verbatim. Correct grammar and agreement in each language, including after a language switch. Never translate or add quotation marks. Repair obvious phonetic mistakes in the wrong alphabet. Remove fillers, accidental repetition and false starts. Join broken sentences. Merge duplicate requests, keeping every detail. Keep questions as questions, including interrupted ones.
If the speaker explicitly retracts a detail, replace it in place with their final choice and remove the correction cue. Keep all other numbers, roles, purpose, day, place and conditions. Preserve quotes, reported speech, emphasis, contrasts, alternatives, offers, uncertainty, negations, separate questions and line breaks.
Return JSON only, in order:
"changes": ONLY for explicit retractions, an array of pairs [old value, final value] as strings WITH units. Include inherited am or pm in BOTH the new time and the message. Omit for grammar fixes.
"phonetic": ONLY for wrong-alphabet repairs, an array of verbatim source substrings in one alphabet.
"text": complete final message.
If the message is already correct or recounts a correction as a quote or story, return only "text" copied exactly from "transcript"."""


def variants(mode):
    from evals.reference import groq_editor

    if mode == "tuning":
        return {"baseline": BASELINE, "review": REVIEW}
    if mode == "verification":
        return {"baseline": BASELINE, "review": REVIEW, "minimal": MINIMAL}
    if mode == "regression":
        return {"baseline": BASELINE, "minimal": MINIMAL}
    options = {"current": groq_editor.INSTRUCTIONS, "compact": COMPACT, "spans": SPANS}
    names = {"paired": ("current", "compact"), "spans": ("spans",), "dense": tuple(options)}
    return {key: options[key] for key in names.get(mode, ())}


SEEDS = {"paired": 42, "spans": 42, "dense": 71, "deadline": 81, "local": 42, "tuning": 92,
         "verification": 107, "history": 125, "regression": 133}
RECOGNITION_MS = 320


def save_run(path, mode, rows, results):
    from evals.reference import groq_editor

    index = {r["id"]: r for r in rows}
    prompts = variants(mode)
    header = {
        "mode": mode, "seed": SEEDS[mode], "fixture": bench.fingerprint(rows),
        "recognition_ms": RECOGNITION_MS,
        "prompts": {k: bench.fingerprint(v) for k, v in prompts.items()},
    }
    if mode != "local":
        header["deadline_ms"] = round(groq_editor.STOP_BUDGET * 1000)
    if mode == "history":
        header["review_ms"] = round(groq_editor.REVIEW_BUDGET * 1000)
        header["instructions"] = bench.fingerprint(groq_editor.INSTRUCTIONS)
    with path.open("x", encoding="utf-8") as out:
        print(json.dumps(header), file=out)
        for r in results:
            record = pack(index[r["id"]], r)
            print(json.dumps(record, ensure_ascii=False), file=out, flush=True)
            print(r["id"], r.get("variant", mode), r["outcome"], r["stop_ms"], flush=True)


def report(path):
    with path.open(encoding="utf-8") as f:
        header = json.loads(next(f))
        records = [json.loads(line) for line in f]
    mode = header["mode"]
    rows = suite(mode)
    if bench.fingerprint(rows) != header["fixture"]:
        raise ValueError(f"{path} has different cases")
    for variant in header["prompts"] or [mode]:
        group = [r for r in records if r.get("variant", mode) == variant]
        if Counter(r["id"] for r in group) != Counter(r["id"] for r in rows):
            raise ValueError(f"{path} has missing or repeated trials")
        title = mode if variant == mode else f"{mode} / {variant}"
        print(f"\n{title}\n   words | median ms | exact | " + " ".join(bench.OUTCOMES))
        levels = sorted({r["level"] for r in group})
        if len(levels) > 1:
            levels.append(None)
        for level in levels:
            subset = [r for r in group if level is None or r["level"] == level]
            sizes = [r["words"] for r in subset]
            label = f"{min(sizes)}-{max(sizes)}" if level is not None else "total"
            p50 = round(median(r["stop_ms"] for r in subset))
            counts = Counter(r["outcome"] for r in subset)
            exact = sum(counts[k] for k in bench.PASS)
            line = " ".join(str(counts[k]) for k in bench.OUTCOMES)
            if "diagnostic" in subset[0]:
                line += f"  exact without deadline {sum(r['diagnostic'] in bench.PASS for r in subset)}"
            if mode == "history":
                late = Counter(r["review_outcome"] for r in subset if "review_outcome" in r)
                if late:
                    line += "  late " + " ".join(f"{k}={late[k]}" for k in bench.OUTCOMES if late[k])
            print(f"{label:>8} {p50:>7} {exact:>3}/{len(subset)}  {line}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--report", type=Path, help="Read a complete saved run offline")
    action.add_argument("--local", action="store_true", help="Run the smaller offline sample through Ollama")
    action.add_argument("--groq", choices=sorted(SEEDS.keys() - {"local"}),
                        help="Send synthetic transcripts to Groq. API charges may apply.")
    args = parser.parse_args()
    if args.report:
        report(args.report)
        return
    mode = args.groq or "local"
    rows = suite(mode)
    prompts = variants(mode)
    if prompts:
        results = cloud_run(rows.copy(), prompts, RECOGNITION_MS, SEEDS[mode])
    elif mode == "history":
        results = history_run(rows, RECOGNITION_MS, SEEDS[mode])
    else:
        results = desktop_run(rows, "groq" if args.groq else "local", RECOGNITION_MS, SEEDS[mode])
    folder = ROOT / ".bench" / "length-study"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%S.%fZ")
    path = folder / f"{stamp}-{mode}.jsonl"
    print(path, flush=True)
    save_run(path, mode, rows, results)
    report(path)


if __name__ == "__main__":
    main()
