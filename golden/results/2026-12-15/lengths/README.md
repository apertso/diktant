# How long can a dictation be before editing suffers?

On this Windows machine, the first clear increase in Groq timeouts appeared around 100 words. At 149–244 words the desktop editor timed out 21 times in 24 trials. In a separate run that waited for replies, 18 of those 24 drafts eventually matched after validation. The evidence supports a time constraint. It gives no reliable word count at which Qwen stops following instructions.

The [previous Groq holdout](../../README.md#paired-runs) improved from 50 to 55 exact matches in 64 trials. Successful corrections stayed at 25. Accepted unchanged controls rose from 25 to 30. The 32 distinct inputs had a median of 8.5 words and a maximum of 44. That benchmark could miss a problem affecting longer speech.

## What arrived in time

The [desktop run](deadline.jsonl) used Diktant's real preconnection, validation and cancellation logic. The [diagnostic run](paired.jsonl) used the same Groq Qwen 3.8 27B instructions, transcript and punctuation-stripped view over a reused HTTPS connection. It waited for a reply with a 10 s socket timeout and applied the same checks. Both assumed 320 ms from Stop to transcript, leaving 620 ms before the app's 940 ms deadline. Timing excludes microphone capture and insertion. These are separate requests, so their timings can differ.

Each row covers 12 drafts. Exact means the accepted result matched the full target, including punctuation. A fallback earns no credit even when the draft was clean.

| Words | Desktop exact | Desktop timeouts | Diagnostic median from Stop | Diagnostic exact by deadline | Diagnostic exact including late replies |
|---|---:|---:|---:|---:|---:|
| 9–15 | 9 | 1 | 560 ms | 9 | 9 |
| 30–39 | 7 | 2 | 657 ms | 9 | 9 |
| 58–71 | 9 | 2 | 716 ms | 10 | 10 |
| 98–116 | 7 | 4 | 871 ms | 7 | 10 |
| 149–179 | 2 | 9 | 1,031 ms | 1 | 9 |
| 213–244 | 0 | 12 | 1,327 ms | 2 | 9 |

Across all 72 desktop trials the editor fixed **23/54**, preserved **11/18** controls, made five other changes, rejected three replies and timed out 30 times. No accepted reply copied an erroneous draft unchanged. All 34 exact results arrived within a second.

Median response length grew from 29.5 to 337.5 tokens while median input grew from 334.5 to 914 tokens. Generating the whole message takes time. With the same measured edits at 98–116 words, 150 ms for recognition would leave enough time for 9 exact replies, 320 ms for 7 and 500 ms for just 1. Network and machine load also vary. Avoid a hard word threshold.

## Did changing the prompt help?

The [paired run](paired.jsonl) randomized prompt order within each case. Both prompts used temperature zero, reasoning disabled and the full JSON reply contract. The shorter prompt cut 155 input tokens and changed wording, so this comparison cannot isolate prompt length. The [replacements run](spans.jsonl) separately asked the model to return only changed spans. The runner applied unique literal replacements in order and passed the result through the existing checks. Neither experimental prompt is used by the app.

Results below apply the 940 ms deadline to diagnostic timings. Each row has 54 drafts needing changes and 18 controls. “Missed” means the editor returned an erroneous draft unchanged. “Other” includes punctuation variants and partial edits. No provider errors occurred.

| Prompt | Median from Stop | Fixed | Preserved | Missed | Other | Rejected | Timed out |
|---|---:|---:|---:|---:|---:|---:|---:|
| Current | 810 ms | 26 | 12 | 0 | 6 | 4 | 24 |
| Shorter | 813 ms | 14 | 11 | 0 | 4 | 20 | 23 |
| Replacements | 535 ms | 26 | 18 | 19 | 1 | 6 | 2 |

Including late replies exposes the difference between the model's words and what Diktant can verify. The first column counts exact text before the checks. The remaining columns count validated outcomes.

| Prompt | Exact candidate | Fixed | Preserved | Missed | Other | Rejected |
|---|---:|---:|---:|---:|---:|---:|
| Current | 62 | 38 | 18 | 2 | 8 | 6 |
| Shorter | 66 | 20 | 18 | 0 | 6 | 28 |
| Replacements | 48 | 28 | 18 | 19 | 1 | 6 |

- The current prompt got the mixed-language name correction right at all six lengths. The English word check rejected it each time. It also missed a Russian agreement error at the two longest lengths.
- All 28 rejected shorter-prompt replies had correct final wording. Diktant could not verify the correction in 16 and flagged a number change in 12. The correction metadata matters even when the text looks right.
- Replacements saved time but resolved only one of 18 explicit self-corrections. At the deadline the six extra exact results over the current prompt were all clean controls.

## Several mistakes in one message

The [independent check](dense.jsonl) used six new 56–82 word English, Russian and mixed drafts plus their six clean versions. The prompts were fixed before those drafts were written. Counts use the same simulated deadline.

| Prompt | Fixed | Preserved | Missed | Other | Rejected | Timed out |
|---|---:|---:|---:|---:|---:|---:|
| Current | 2 | 6 | 0 | 1 | 2 | 1 |
| Shorter | 1 | 5 | 0 | 0 | 2 | 4 |
| Replacements | 2 | 6 | 0 | 4 | 0 | 0 |

The current prompt's other edit joined two sentences and read naturally. One rejection blocked a correct Russian edit, the other caught a question turned into a statement. The late reply was correct. With replacements, four replies fixed only part of the message.

## Limits and next experiment

The [main fixtures](../../../lengths.json) repeat 12 base cases at six lengths across three topics. Each language group has a false sentence break, a grammar error, a self-correction and a clean control. Edits occur near the beginning, middle or end. Location, language and task are not independently randomized. These are matched comparisons with one trial per combination. The longest input was 1,452 characters, below the 3,500-character limit. They cannot diagnose what a recognizer heard from a microphone. Local CPU tests overlapped part of the cloud measurements.

The warmed [local subset](local.jsonl) used the Windows selection policy on six cases at four lengths and a 20 s editing timeout. Three of 12 needed edits were fixed by preprocessing. Eight of 12 controls were preserved. One fix was missed, four replies differed, two were rejected and six timed out. No exact result arrived within a second. The smaller sample and different timeout preclude a direct ranking.

Keep the current production instructions and one-second target. For a late result, test keeping the draft immediately available and offering the checked suggestion for manual review without automatically overwriting inserted text. Replaying the same diagnostic timings with a 1,440 ms review window would recover nine fixes and five controls beyond the 940 ms result. Separately test correction metadata and mixed-language validation against new examples of both genuine retractions and unintended deletions.

[Reproduction instructions](../../../README.md#dictation-length-and-prompt-comparisons) · [Benchmark](../../../../benchmark_lengths.py) · [Multi-error cases](../../../dense.json)
