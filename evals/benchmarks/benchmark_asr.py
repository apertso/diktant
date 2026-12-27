"""Score saved speech recognition runs offline. Keep meaning judgments separate from raw WER."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

from evals.golden import errors, tokens


def load_reviews(folder):
    """Share judgments across recognizers only for the same recording and exact text pair."""
    path = folder / "meaning-review.json"
    reviews = {}
    if path.exists():
        for item in json.loads(path.read_bytes()):
            key = item["sha256"], item["reference"], item["text"]
            if key in reviews or item["meaning"] not in ("preserved", "changed", "unclear"):
                raise ValueError(f"Duplicate or invalid judgment in {path}")
            reviews[key] = item["meaning"], item["reason"]
    return reviews


def score(digest, reference, text, reviews):
    expected = tokens(reference)
    if not expected:
        raise ValueError("Missing spoken reference")
    # Even identical word sequences can change meaning through punctuation.
    if not text.strip():
        meaning, reason = "changed", "Empty transcript"
    elif reference == text:
        meaning, reason = "preserved", "Identical transcript"
    else:
        meaning, reason = reviews.get((digest, reference, text), ("pending", "Needs review"))
    return dict(words=len(expected), raw_errors=errors(expected, tokens(text)),
                meaning=meaning, reason=reason)


def summary(rows):
    counts = Counter(row["meaning"] for row in rows)
    words = sum(row["words"] for row in rows)
    mistakes = sum(row["raw_errors"] for row in rows)
    return (f"{len(rows)} clips  |  {counts['preserved']} preserved, {counts['changed']} changed, "
            f"{counts['unclear']} unclear, {counts['pending']} pending  |  "
            f"raw WER {mistakes}/{words} ({mistakes / words:.2%})")


def score_report(path):
    """Read the local GigaAM or generic cloud result format, without trusting stored scores."""
    reviews = load_reviews(path.parent)
    rows = []
    seen = set()
    for row in json.loads(path.read_bytes()):
        clip = row.get("clip")
        if not isinstance(clip, str) or clip in seen or Path(clip).name != clip or not clip.endswith(".wav"):
            raise ValueError(f"Duplicate or invalid recording: {clip}")
        seen.add(clip)
        audio = path.parent / clip
        digest = sha256(audio.read_bytes()).hexdigest()
        reference = audio.with_suffix(".txt").read_text(encoding="utf-8-sig").strip()
        if row.get("reference") != reference or row.get("sha256") != digest:
            raise ValueError(f"{path.name} has an outdated recording or reference for {clip}")
        text = row.get("text", row.get("gigaam"))
        if not isinstance(text, str):
            raise ValueError(f"{path.name} must contain one recognizer's transcripts")
        rows.append(dict(clip=clip, sha256=digest, reference=reference, text=text,
                         **score(digest, reference, text, reviews)))
    if not rows:
        raise ValueError(f"No transcripts in {path}")
    return rows


def review_pending(folder, runs):
    """Review each distinct pair once, without showing the recognizer or its WER."""
    path = folder / "meaning-review.json"
    records = json.loads(path.read_bytes()) if path.exists() else []
    pending = {(r["sha256"], r["reference"], r["text"]): r
               for run in runs for r in run if r["meaning"] == "pending"}
    if pending:
        print("Compare the intended message and details against the reference. "
              "Allow equivalent numbers, units, fillers and punctuation. "
              "Check negation, who does what, technical terms, quantities and final choices. "
              "Listen to the recording if needed. Mark ambiguity as unclear.")
    for key in sorted(pending):
        row = pending[key]
        print(f"\n{row['clip']}\nReference   {row['reference']!r}\nTranscript  {row['text']!r}")
        choice = input("Meaning and details  [p]reserved, [c]hanged, [u]nclear, Enter to skip > ")
        label = {"p": "preserved", "c": "changed", "u": "unclear"}.get(choice.strip().lower())
        if label:
            records.append(dict(clip=row["clip"], sha256=row["sha256"], reference=row["reference"],
                                text=row["text"], meaning=label, reason=input("Reason > ").strip()))
            path.write_text(json.dumps(records, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--review", action="store_true", help="judge new transcript pairs locally")
    parser.add_argument("reports", type=Path, nargs="+")
    args = parser.parse_args()
    folders = {path.resolve().parent for path in args.reports}
    if len(folders) != 1:
        parser.error("Use reports in the same recording folder")
    try:
        runs = [score_report(path) for path in args.reports]
    except (OSError, ValueError, KeyError) as exc:
        parser.error(str(exc))
    if any({r["clip"] for r in run} != {r["clip"] for r in runs[0]} for run in runs[1:]):
        parser.error("Reports cover different recordings")
    if args.review:
        review_pending(folders.pop(), runs)
        runs = [score_report(path) for path in args.reports]
    for report, results in zip(args.reports, runs):
        print(f"{report.stem}  {summary(results)}")
        for result in results:
            if result["meaning"] != "preserved":
                print(f"  {result['clip']}  {result['meaning']}  {result['reason']}")
