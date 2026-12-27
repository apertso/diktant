# Editor experiments

These are historical results from specific models, prompts and devices, including the [original local trials](2026-12-13.md).

**Latency target.** Diktant aims for a usable draft within one second of Stop. This is a design target, not a guarantee. The runs below show which paths met it on the tested machines.

## 19 December 2026 · Windows speech recognition

Use local GigaAM v4 as the sole recognizer. Keep Groq selected for this installation. The [decision record](2026-12-19-recognition.md) separates recognition errors from final message quality, editing outcomes and latency.

## 17 December 2026 · Concise dictation

Use one style for Windows message editing and Android Polish. Let the model read the full transcript, combine restatements and retain independent requests. Keep the existing provider choices, 940 ms Groq cutoff and original draft. An indirect question can lose a redundant negative alternative when its question marker survives. Substantial cuts also need evidence that details survived across the draft.

The [22 regression cases](../fixtures/concise.json) include 12 edits and 10 controls. Each Windows run used seed 42, one pass and 320 ms of simulated recognition. Stop times exclude insertion. Compare against the prompts and checks from `6bad53f` with the same scorer. The first run used the selected prompts. The final run tightened checks for lost sentences, indirect requests and polite wording. Some runs overlapped with build or test work. The results describe these examples and machine conditions. Both prompts and checks were tuned during the study.

| Run | Corrected | Preserved | Missed | Unexpected | Rejected | Timeout | Median ms | Matches ≤1 s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Groq before](2026-12-17/concise-groq-original.json) | 4 | 10 | 5 | 2 | 1 | 0 | 537 | 14 |
| [Groq first run](2026-12-17/concise-groq-selected.json) | 11 | 10 | 0 | 0 | 1 | 0 | 543 | 21 |
| [Groq final checks](2026-12-17/concise-groq-final.json) | 10 | 9 | 1 | 0 | 1 | 1 | 593 | 19 |
| [On-device before](2026-12-17/concise-local-original.json) | 3 | 10 | 5 | 3 | 1 | 0 | 2002 | 0 |
| [On-device first run](2026-12-17/concise-local-selected.json) | 6 | 9 | 2 | 3 | 2 | 0 | 2239 | 0 |
| [On-device final checks](2026-12-17/concise-local-final.json) | 6 | 9 | 2 | 3 | 2 | 0 | 2878 | 0 |

Groq improved on fragmented requests and redundant introductions. It still rejected a valid Russian restatement as missing details. One clean question timed out in the final run. On-device editing improved at shortening introductions. It sometimes retained redundant clauses or changed the formality of Russian text. A rejected edit to a quoted heading left the original intact. The on-device path exceeded the one-second target.

Separate runs during tuning covered [local self-corrections](2026-12-17/revisions-local-selected.json) with nine corrections and eight controls preserved, [Groq self-corrections](2026-12-17/revisions-groq-selected.json) with seven corrections, eight controls preserved and two rejected time changes, and [Groq audit cases](2026-12-17/audit-groq-selected.json) with six corrections, five controls preserved and one rejection. None timed out. In ten additional drafts before the last validation changes, both editors kept four clean messages. Groq corrected three and missed three. Local editing corrected two, missed one and produced three other wordings. One changed who was supposed to ask a question. The new validation rejected that change in a follow-up check.

## 15 December 2026 · Reviewing late Groq replies on Windows

**Decision.** Keep the 940 ms automatic deadline. Offer a checked late edit for manual copying in Recent dictations for requests that finish within three seconds of Stop. Adopt the Qwen prompt labeled `minimal` and verify mixed-language retractions against the surrounding words. In the [follow-up study](2026-12-15/review/README.md), 15 of 24 late results were exact corrections. A wrong-alphabet repair lost required metadata in the regression run and fell back to the original.

## 15 December 2026 · Dictation length and the Groq deadline

**Keep the current prompt and deadline.** In the [length study](2026-12-15/lengths/README.md), Windows timed out on 21 of 24 trials with 149–244 words. In a separate run allowing late replies, 18 of those 24 drafts eventually matched after validation. The shorter prompt produced more correct text but also more rejected replies. Returning only changes missed 19 necessary fixes. Test a reviewable late suggestion for long dictations and investigate rejected edits with fresh controls before changing the app.

## 15 December 2026 · Whole-message editing on Windows

**Decision.** Use Gemma 4 E2B for ordinary dictation in both languages. Reserve Murmur LFM3 for likely self-corrections in Russian and mixed speech. Keep one model per take, the existing retry limits and the original draft. Keep Qwen 3.8 27B for optional Groq editing.

The original router sent every Cyrillic draft to LFM3. With the new prompts that policy scored 30/40 on development. [Gemma alone](2026-12-15/development-gemma-single.json) scored 34/40 and [LFM3 alone](2026-12-15/development-lfm3-single.json) scored 29/40. Gemma [missed three Russian restarts](2026-12-15/revisions-gemma-single.json) in the separate 17-case suite. The [selected policy](2026-12-15/revisions-local-selected.json) retained all nine corrections and eight controls with no rejections or timeouts. Its development score was one below Gemma alone. Both models together occupied about 5,861 MiB when resident. Requiring both remains a cost of handling those restarts.

**What worked.** Separating the draft from the output cue helped Gemma keep requests as text. Using a different short instruction for revisions preserved questions and final choices. Removing example conversations reduced context and eliminated the opportunity to copy a sample. The native LFM3 format stayed in place. For Groq, keeping both views helped with broken sentences and words recognized in the wrong alphabet. Asking for only the text field on clean input reduced invalid correction metadata. A general quotation check blocks unsupported changes that a plausible replacement pair could otherwise pass.

### Paired runs

The [development cases](../fixtures/development.json) include exploratory examples. The [holdout](../fixtures/holdout.json) was written separately before selecting the final policy. It was also used to check an intermediate candidate. Retire it to regression coverage after this session and bring fresh cases to the next optimization. No targets were changed to fit replies.

Every row links to the underlying trials. The two latency columns give simulated Stop-to-result times in milliseconds, including failures. Local editors ran once per case. Groq ran twice in shuffled order. Repetitions test consistency. The same 320 ms recognition allowance and seed 42 were used throughout. There were no provider or editor errors in these paired runs.

| Suite and path | Exact | Corrected | Preserved | Missed | Unexpected | Rejected | Timed out | Median | p95 | Exact ≤1 s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| [Development · local before](2026-12-15/development-local-original.json) | 20/40 | 11 | 9 | 3 | 12 | 5 | 0 | 2403 | 3621 | 0 |
| [Development · local after](2026-12-15/development-local-selected.json) | 33/40 | 13 | 20 | 1 | 3 | 3 | 0 | 1794 | 3938 | 0 |
| [Holdout · local before](2026-12-15/holdout-local-original.json) | 20/32 | 8 | 12 | 1 | 6 | 5 | 0 | 2533 | 5860 | 0 |
| [Holdout · local after](2026-12-15/holdout-local-selected.json) | 26/32 | 11 | 15 | 1 | 2 | 3 | 0 | 1859 | 4923 | 0 |
| [Development · Groq before](2026-12-15/development-groq-original.json) | 60/80 | 34 | 26 | 0 | 6 | 14 | 0 | 532 | 657 | 60 |
| [Development · Groq after](2026-12-15/development-groq-selected.json) | 73/80 | 35 | 38 | 0 | 0 | 7 | 0 | 517 | 627 | 73 |
| [Holdout · Groq before](2026-12-15/holdout-groq-original.json) | 50/64 | 25 | 25 | 0 | 4 | 8 | 2 | 547 | 714 | 50 |
| [Holdout · Groq after](2026-12-15/holdout-groq-selected.json) | 55/64 | 25 | 30 | 0 | 2 | 6 | 1 | 541 | 693 | 55 |

**Regressions and limits.** No local case lost an exact match, though development p95 increased. The local holdout still had a missed bilingual agreement error, two punctuation or case deviations and three rejections. Neither local run reached the one-second target with the simulated recognition delay. Groq lost one trial on a Russian question fragment that became a statement and another on an English word correction that timed out. Both kept the source. Its two unexpected holdout edits repaired agreement but changed punctuation and capitalization. Both runs rejected two quoted corrections per pass. The model still needs improvement on quoted speech. Local preprocessing had already corrected three development cases before model evaluation.

**Fresh check.** After freezing the two Windows policies, I wrote [12 further messages](../fixtures/audit.json) on unrelated topics. Local matches went from 8 to 11. The selected policy corrected four drafts, preserved seven and rejected one correct edit involving a repeated measurement unit. Local cleanup had already resolved one weekday change. Both Groq runs corrected six, preserved five and changed the punctuation of one reminder. Neither path timed out. These checks are separate from the table. They can now be replayed with `--suite audit`.

Two real-time WAV spot checks also preserved their drafts. The English question took 679 ms from Stop with Groq. The mixed review took about 1.50 s with local editing, including 302 ms for recognition. These individual timings exclude insertion.

Compare saved results without Ollama or a network connection from the project root.

```powershell
$runs = "evals/results/2026-12-15"
.\.venv\Scripts\python.exe -m evals.benchmarks.benchmark_editors --compare "$runs/holdout-local-original.json" "$runs/holdout-local-selected.json"
```

### Screening alternatives

The initial screen used 22 short synthetic cases, 11 needing edits and 11 controls. All local models ran on the same i7-1165G7 CPU through Ollama with three threads, a 4,096-token context and temperature zero. Each used its own input format, one attempt and the same local revision checks. Chat models used an early prompt. The cold column measures the first short request after unloading the runner. The median excludes that request and recognition. Memory is the sampled llama-server working set in MiB with one runner loaded. Machine load varied and model files could still be in the OS cache. Use this screen to shortlist candidates. The paired runs above use the full application path.

| Model | Exact | Corrected | Preserved | Missed | Unexpected | Rejected | Errors | Cold s | Median s | MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Spokenly Cleanup 1 | 10 | 3 | 7 | 3 | 4 | 5 | 0 | 1.60 | 0.56 | 1196 |
| Murmur Qwen3.5 0.8B | 12 | 5 | 7 | 3 | 2 | 5 | 0 | 2.23 | 1.03 | 666 |
| Qwen3 1.7B | 8 | 2 | 6 | 7 | 3 | 4 | 0 | 3.30 | 1.30 | 1814 |
| Gemma 4 E2B | 13 | 9 | 4 | 0 | 3 | 6 | 0 | 5.45 | 1.55 | 4654 |
| Qwen3.5 0.8B | 2 | 1 | 1 | 2 | 9 | 7 | 2 | 6.00 | 1.99 | 1545 |
| Granite 4 3B | 10 | 6 | 4 | 0 | 6 | 6 | 0 | 6.82 | 2.00 | 2383 |
| Murmur LFM3 1.7B | 14 | 8 | 6 | 1 | 3 | 4 | 0 | 2.79 | 2.24 | 1144 |
| Girgur 2B | 12 | 6 | 6 | 1 | 4 | 5 | 0 | 3.61 | 2.40 | 1335 |
| Murmur Qwen3.5 2B | 12 | 6 | 6 | 2 | 3 | 5 | 0 | 3.71 | 2.51 | 1335 |

No local screen timed out. Spokenly completed 21 of 22 calls under one second but corrected only three messages. Two Groq models, Qwen 3.6 and 3.8 27B, each matched 19/22 with the same exploratory prompt and the same three misses. The small median difference (524 and 552 ms from simulated Stop) did not justify switching. Gemini returned quota errors on 22 of 40 attempts in a separate terminal trial, so it was excluded from ranking. The runner now stops a cloud sweep on provider error.
