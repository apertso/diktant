"""Replay the shared golden fixtures through the installed Android debug APK."""
import argparse
import json
from statistics import median
import sys
import wave
import zipfile

from device import PKG, ROOT, PROJECT, adb, private, upload

sys.path.insert(0,str(PROJECT))
from evals.golden import DATA, cases, errors, matches, tokens
from evals.reference.editing import clean, _murmur_prompt


def fixtures():
    inputs = {name:[r[:-1] for r in cases(name)] for name in ("guards","text")}
    inputs["audio"] = [c["id"] for c in cases("audio")]
    inputs["editor"] = [dict(id=c["id"],input=c["input"]) for c in cases("editor")]
    path = ROOT / "build/cases.zip"
    path.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        def add(name, data):
            z.writestr(zipfile.ZipInfo(name),data,compress_type=zipfile.ZIP_DEFLATED)
        add("inputs.json",json.dumps(inputs).encode())
        for key in inputs["audio"] + ["long120","long300"]:
            wav = PROJECT / ".bench" / (key+"16.wav") if key.startswith("long") else DATA / "audio" / (key+".wav")
            if not wav.exists() and key.startswith("long"):
                continue
            with wave.open(str(wav)) as w:
                assert (w.getframerate(), w.getnchannels(), w.getsampwidth()) == (16000,1,2)
                add(key+".pcm",w.readframes(w.getnframes()))
    private("mkdir -p cache")
    upload(path,"cache/cases.zip")


def run(suite, threads):
    print(f"Running {suite}",flush=True)
    options = ["-e","threads",str(threads)] if threads else []
    output = adb("shell","am","instrument","-w","-e","suite",suite,*options,PKG+"/.Checks", timeout=480)
    if "Diktant checks completed" not in output:
        raise RuntimeError(output)
    result = json.loads(private("cat cache/checks.json"))
    (ROOT / f"build/{suite}.json").write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding="utf-8")
    return result


def check(suite, r):
    failed = 0
    if suite == "text":
        for name in ("text","guards"):
            rows = cases(name)
            n = 0
            for key, *_, expected in rows:
                actual = r[name][key]
                if actual != expected:
                    print(f"FAIL {key}: {actual!r} (expected {expected!r})")
                    n += 1
            print(name, f"{len(rows)-n}/{len(rows)}")
            failed += n
    elif suite in ("batch","realtime","smoke"):
        mistakes = words = exact = variants = 0
        times = []
        print("Load and warm-up",r["load"],"ms")
        for c in cases("audio")[:1 if suite=="smoke" else None]:
            key = c["id"]
            row = r["audio"][key]
            raw,text = row["raw"],row["text"]
            ref = tokens(c["spoken"])
            mistakes += errors(ref,tokens(raw))
            words += len(ref)
            times.append(row["ms"])
            if matches(c["expected"],text):
                exact += 1
                label = "PASS"
            elif "allowed" in c and matches(c["allowed"],text):
                variants += 1
                label = "VARIANT"
            else:
                failed += 1
                label = "FAIL"
            print(f"{label:8} {key:16} {times[-1]:4} ms  {row['segments']} segments")
            if label != "PASS" or suite == "smoke":
                print(f"  Raw {raw!r} -> {text!r}")
            if suite == "smoke" and raw != c["spoken"]:
                print("Smoke transcript differs in punctuation or wording")
                failed += 1
        print(f"{exact} matched, {variants} variants, {failed} failed. Raw WER {mistakes}/{words} ({mistakes/words:.1%})")
        if suite == "realtime":
            print(f"Stop to draft {median(times)} ms median, {max(times)} ms max, {sum(t<=1000 for t in times)}/{len(times)} within 1 s")
            failed += int(max(times)>1000)
        else:
            print(f"Batch {sum(times)} ms")
    elif suite == "editor":
        print("Editor load and first edit",r["warmup"],"ms")
        times = []
        for c in cases("editor"):
            row = r["editor"][c["id"]]
            assert row["prompt"] == _murmur_prompt(clean(c["input"]),"lfm3"), "Prompt differs"
            valid = matches(c["expected"],row["text"])
            failed += int(not valid)
            times.append(row["ms"])
            action = "blocked" if row["blocked"] else "unchanged" if clean(c["input"])==row["text"] else "changed"
            print("PASS" if valid else "FAIL",c["id"],times[-1],"ms",action)
            if not valid or row["blocked"]:
                print(f"  {row['candidate']!r} -> {row['text']!r}")
        print(f"Editor {len(times)-failed}/{len(times)}, median {median(times)} ms")
    elif suite in ("long","five"):
        row = next(iter(r["audio"].values()))
        print(f"{row['duration']} ms audio, {row['segments']} segments, {len(tokens(row['text']))} words, {row['ms']} ms " +
              ("after Stop" if suite=="long" else "batch"))
        failed += int(not row["text"] or row["segments"] < 15 or suite=="long" and row["ms"]>1000)
    elif suite=="floating":
        target = next(c["expected"] for c in cases("audio") if c["id"]=="en-recipient")
        failed += int(r["checks"] != "passed" or not matches(target,r["inserted"]))
        print("Android editor insertion, selection, cancellation, focus changes and passwords:", r["checks"])
    elif suite=="ui":
        targets = {c["id"]:c["expected"] for c in cases("audio")}
        assert matches(targets["en-recipient"], r["first"])
        assert matches(targets["ru-amount"], r["second"])
        assert matches(cases("editor")[0]["expected"],r["polished"])
        print(r)
    elif suite=="mic":
        print(r)
        failed += int(r["frames"] < 50 or not r["signal"])
    return failed


if __name__=="__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("suites",nargs="*",default=["text","batch","editor"])
    p.add_argument("--threads",type=int,choices=[1,2,3,4])
    args = p.parse_args()
    if not set(args.suites) <= {"smoke","text","batch","editor","realtime","long","five","mic","ui","floating"}:
        p.error("Unknown suite")
    fixtures()
    failures = sum(check(s,run(s,args.threads)) for s in args.suites)
    sys.exit(int(bool(failures)))
