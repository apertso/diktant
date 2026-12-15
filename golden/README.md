# Diktant golden tests

The shared suite covers English and Russian ordinals, missing punctuation, sentence splits, bilingual tasks, repeated labels and everyday prose that should keep its wording. The English pause cases pair recognition errors such as “Из Freezing” and “I. Да. I” with genuine Russian phrases, names and questions that should survive cleanup. Run the same fixtures through [the Android checks](../android/README.md#phone-checks) with `android/tests.py text batch editor`. The separate `floating` check covers editor insertion and cancellation.

The reference files are fixed inputs and human-readable targets. The runner never updates them. A new transcript should change the expected results only when the intended wording or policy changes. Keep private recordings outside this folder.

Run `.\golden.cmd` from the project root for the regular comparison. Run `.\golden.cmd --realtime` separately to test the Smart deadline. Both return a nonzero exit code for a failed check. Missing models or fixtures also stop the run. The local setup is in [README](../README.md).

## Comparing whole-message editors

Use the [development set](development.json) to compare prompts, individual editors and routing policies. The [holdout](holdout.json) uses different topics and wording, including longer passages. Reserve it for checking a frozen candidate. The existing [revisions](revisions.json) suite checks self-corrections independently. Every suite contains both changes and controls.

Run from the project root. Each invocation saves a new UTC-stamped file under `.bench/editors`. A run exits with status 1 if any trial misses its target. The comparison exits with status 1 if any individual case loses exact matches, even when the total improves.

```powershell
$python = ".\.venv\Scripts\python.exe"
& $python benchmark_editors.py --label baseline
& $python benchmark_editors.py --editor gemma --label single
& $python benchmark_editors.py --editor lfm3 --label single
& $python benchmark_editors.py --suite revisions
& $python benchmark_editors.py --suite holdout --repeat 2 --label candidate
& $python benchmark_editors.py --suite audit
& $python benchmark_editors.py --compare BEFORE.json AFTER.json
```

Replace the last two paths with saved reports. Comparison is offline. It checks the scoring version, case fingerprint and simulated recognition delay, and compares pass rates per ID across repeats. Each report includes the editor and model, code fingerprints, machine information, label, seed, order, drafts, delivered text, diagnostics and timings. Local reports also sample total memory used by running llama-server processes before and after the suite. This includes other resident models and can miss peaks. For a cold-start comparison, begin with the runners unloaded. Keep unrelated workloads and the starting state comparable. The first call counts.

The default `--editor local` runs the Windows selection policy. An editor name forces one local backend with its usual template and checks. Only explicit `--editor groq` or `--editor gemini` sends synthetic text using a saved key. Charges may apply. Gemini is measured without local fallback to isolate the provider. A provider error stops the cloud run. Rejections and timeouts remain separate outcomes.

**Reading a run**

- An accepted edit must match the target exactly. A correct unchanged reply is **preserved**. Copying a draft that still needs work is **missed**. Other accepted changes are **unexpected**. Review those by hand for punctuation variants and changes of meaning. A rejected reply, timeout or error earns no credit even if fallback preserved a control.
- The comparison uses the draft each editor actually saw. If local cleanup already fixed the input, an unchanged model reply counts as preservation. Groq sees the original. Compare total matches across paths and compare corrections on the same input stage.
- Times are milliseconds. Editing includes local preparation, checks and retries. Stop time uses a fixed 320 ms recognition delay, adjustable with `--recognition-ms`. Groq connects during that interval and shares its real 940 ms deadline with it. For other paths the delay is added to the measured edit. Use real-time audio replay separately. The benchmark excludes microphone capture and insertion.
- `stop_p95` uses the nearest rank, including fallbacks. `exact_1s` counts only accepted exact results delivered within one second. `variable` counts distinct cases whose output or outcome changed across trials. Use the same `--seed` and `--repeat` for paired runs. Repeats measure consistency and do not increase the number of independent examples.

**Adding an editor or a session**

The scorer takes a callable. To test a different runtime without changing Diktant, call `benchmark_editors.trials(rows, edit, repeat, seed)` with `rows = golden.cases("development")`. The callable receives only the transcript and returns a dictionary with `model`, `draft`, `result`, `issue` (empty for success), `edit_ms` and `stop_ms`. Use `summary(list(...))` to score it or pass the callable to `run(args, edit)` with the same arguments as the CLI. Keep model-specific request formats and checks in the adapter.

Keep selected paired reports and a short decision record in [results](results/README.md). Record the hypothesis, model version, conditions, regressions and reason for keeping or rejecting the change. Use fresh, anonymized wording and unrelated topics in both languages for each new validation round. Once a failure guides tuning it belongs to regression coverage. Rotate in new unseen cases before claiming generalization. Keep previous references and reports together when versioning a suite. Never put benchmark examples in a production prompt.

## Dictation length and prompt comparisons

Read the [Windows length study](results/2026-12-15/lengths/README.md) or replay a saved report offline from the project root.

```powershell
$python = ".\.venv\Scripts\python.exe"
& $python benchmark_lengths.py --report golden/results/2026-12-15/lengths/paired.jsonl
```

Each new run writes a separate file in `.bench/length-study`. Use `--local` for 24 trials after two Ollama warm-ups. Only `--groq` sends synthetic text using the configured key. API charges may apply.

| Argument | Trials | What it measures |
|---|---:|---|
| `--groq paired` | 144 | Current and shorter prompts, randomized within each draft |
| `--groq deadline` | 72 | Current Windows Groq editor with actual cancellation |
| `--groq spans` | 72 | Experimental reply with only literal replacements |
| `--groq dense` | 36 | All three prompts on six multi-error drafts and six matching controls |
| `--groq tuning` | 112 | Original and alternative instructions on 56 familiar cases |
| `--groq verification` | 84 | Three Qwen prompts on 28 [review cases](review.json) |
| `--groq regression` | 192 | Original and selected prompts on 96 regression cases |
| `--groq history` | 52 | Actual desktop timing policy, with late outcomes reported separately |

[Length cases](lengths.json) grow around a fixed edit or control. [Dense cases](dense.json) include several interacting problems. All scores compare with the original input, so local preprocessing can earn a correction. For prompt comparisons the runner waits for late replies to distinguish a bad edit from a missed deadline. The deadline run uses the app's own timer. All modes assume 320 ms of recognition and exclude insertion. Reporting validates the fixture fingerprint and trial counts.

The [late review experiment](results/2026-12-15/review/README.md) records the prompt change. New runs labeled `current` use the installed instructions. The original prompt remains available as `baseline` for direct comparisons. Check the prompt hashes in the JSONL header when comparing different runs. The history runner waits for each pending review before starting the next trial. Its `stop_ms` is the initial decision, and `review_ms` is the time from Stop to the later outcome. Only an accepted change is eligible to appear as a suggestion.

## What is measured

- [Revisions](revisions.json) tests **On-device AI** after recognition. Run `.\golden.cmd --revisions` with both Ollama models available. It checks the exact finished message, separates corrections from unchanged replies and counts rejected edits and timeouts even when fallback gives the expected text. The timer includes cleanup, model calls, retries and checks. It excludes recognition and pasting.
- [Text](text.json) contains an ID, a rough transcript and an exact target, including punctuation, capital letters and line breaks. Cases include anonymized examples from the microphone trials and controls with similar wording where a change would be wrong.
- [Guards](guards.json) contains an ID, a draft, a candidate rewrite and the expected Smart accept/reject decision. Test both a real mistake and the corresponding valid edit when adding a guard.
- [Audio](audio.json) separates the **spoken** script from the **expected** final wording. The clips are fixed 16 kHz mono PCM16 files. The Russian voice is Piper Irina and the English clips use Windows speech synthesis. The bilingual clips combine voices. No personal microphone audio was saved. The clips test repeatability, not the accuracy of a particular speaker's accent.
- [Editor](editor.json) contains six independent messages for the same Murmur LFM3 model. Each goes through fast cleanup, a full model request, and the Smart checks. A rejected candidate uses the draft and is reported as blocked. One case requires a real grammar correction, so an editor that just copies the draft fails. Times include the call and exclude a single warm-up. These full requests measure editing time separately from the Smart deadline.

The audio report counts substitutions, deletions and insertions against the spoken words, divided by the total reference word count. It ignores case and punctuation and treats ё like е. The output comparison preserves word order, numbers, question endings and line breaks. One allowed variant omits the article “the” in the roadmap clip. It appears separately and still counts as a recognition error. The exact text tests cover punctuation and product spelling.

Batch mode processes the fixed recordings as fast as possible. Real-time mode feeds 20 ms frames at speech speed and starts the clock at the last frame. It includes remaining recognition, validation and the wait for any background edits. It fails on a delay over one second. CPU load affects timing. Check the per-clip status to distinguish a fast draft from a completed edit.

## Optional Groq and Cerebras comparison

The comparison uses a shared prompt and local Polished fallback to measure both providers under the same conditions. To try the [desktop Groq editing policy](../README.md#optional-groq-editing) with its own prompt, checks and time limit, run the following command from the project directory. It sends one synthetic draft to Groq with the saved key or `GROQ_API_KEY`. The output gives both the time spent editing and the full wait after Stop.

```powershell
.\diktant.cmd --mode groq --realtime --wav .\golden\audio\en-question.wav
```

Run these commands from the project root. The first times local recognition and cleanup on the synthetic clips at recording speed. The second opens a masked Windows prompt for one run. Leave a field blank to skip that provider.

```powershell
.\.venv\Scripts\python.exe .\benchmark_cloud.py --prepare
.\.venv\Scripts\python.exe .\benchmark_cloud.py --prompt
```

The benchmark sends only the cleaned synthetic drafts and editing instructions to the selected providers. API charges may apply. Keys entered in the prompt stay in memory for the run. Without `--prompt`, the script reads `GROQ_API_KEY` and `CEREBRAS_API_KEY` from the process environment. Use `--provider groq` or `--provider cerebras` to select one. The regular golden tests and the app’s settings are unaffected.

Both [Groq](https://console.groq.com/docs/reasoning) and [Cerebras](https://inference-docs.cerebras.ai/capabilities/reasoning) use Qwen 3.8 27B with `reasoning_effort` set to `none`. The requests use the same cleaned draft, prompt, output limit and temperature. Each request opens a fresh HTTPS connection by default. Add `--reuse` to test connection reuse separately.

The benchmark caches the shared recognition timings in `.bench/synthetic-stop.json`. Repeat `--prepare` after changing the clips, recognizer or cleanup rules. The per-provider JSON files in `.bench` give two times from Stop. `stop_to_check_s` includes the shared recognition wait, complete reply and rewrite checks. `stop_to_result_s` also includes any local Polished fallback. Only cloud replies that pass the checks count toward the one-second target. A reply can pass unchanged. The delay between requests for rate limits is excluded. A provider error can stop a run early, so check the number of replies before comparing medians.

## Optional ASR comparison

The regular run uses GigaAM v4 INT8. `.\golden.cmd --parakeet` runs the same audio tests with the cached [Parakeet v3 INT8 export](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx). On a new machine the one-time setup for this optional comparison is below. A nonzero exit indicates which reference expectations the alternative recognizer missed.

```powershell
.\.venv\Scripts\python.exe -c "from speech import load_asr; load_asr(download=True, recognizer='parakeet')"
```

## Comparing an Android device

The optional comparison uses only the six fixed test phrases. It leaves the live dictation configuration unchanged. The phone would run the **whole text editor**. The laptop would continue to handle audio, recognition, checks and fallback. A connection is only useful if it delivers a consistent speed or laptop load improvement after transfer time, including repeated runs as the phone warms up.

The same [Murmur LFM3 Q4_0 file](https://huggingface.co/satoshiNakomoroReal/murmur-cleanup/tree/4568426cc5992d3a4b2b307f7f4760db45ac1d52) is needed on both devices. Its SHA-256 is `2d3ffe87ee0a50b2cb7ea1087d16f2a02bfd106841b8ec96047812134ade9d52`. The comparison expects a [llama.cpp Android build](https://github.com/ggml-org/llama.cpp/blob/master/docs/android.md) with the [server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md) bound to the phone's own loopback address. An example in the phone's terminal is below.

```sh
llama-server -m murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf --host 127.0.0.1 --port 8080 -c 4096 -np 1 -t 3
```

For a phone already authorized for [USB debugging with ADB](https://developer.android.com/tools/adb#forwardports), start the server on the phone and run the two commands below from the laptop. The second command selects a single USB device, temporarily forwards a free port, then removes that forward even if the request fails. It never installs an app or changes live dictation settings.

```powershell
.\golden.cmd --editor-only
.\golden.cmd --android
```

Stop the server on the phone after the trial. For an existing loopback llama-server, use `.\golden.cmd --llama-port 8080` with its local port. The [POCO X7 Pro trial](../BENCHMARK.md#poco-x7-pro-over-usb) used a temporary Android server and USB forwarding. A future run requires starting the phone server again. Internet latency remains unmeasured.
