# Late edits and the Windows Groq prompt

**Decision.** Keep the 940 ms deadline for automatic editing. Allow the same request to finish within three seconds of Stop for manual review. Use the Qwen 3.8 27B instructions labeled `minimal`. The [previous study](../lengths/README.md) found that returning only changed phrases often missed self-corrections. All prompts here return a full message.

## What users can review

The [history run](history.jsonl) used the desktop Groq client, preconnection, validation, foreground deadline and background handoff. It covered the 28 review cases and 24 longer drafts from the length study. All 52 initial decisions took less than one second, including fallback. Median time was 882 ms and the slowest was 955 ms. The timer includes 320 ms of simulated recognition. It excludes microphone capture, clipboard operations and the time to display a suggestion.

| Words | Trials | Fixed on time | Preserved on time | Missed | Other | Rejected | Timed out | Correct late suggestions |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 9–27 | 16 | 4 | 10 | 0 | 0 | 1 | 1 | 1 |
| 82–91 | 6 | 3 | 3 | 0 | 0 | 0 | 0 | 0 |
| 149–179 | 18 | 2 | 3 | 1 | 0 | 1 | 11 | 6 |
| 213–244 | 12 | 0 | 0 | 0 | 0 | 0 | 12 | 8 |
| Total | 52 | 9 | 16 | 1 | 0 | 2 | 24 | 15 |

Of the 30 drafts that needed a fix, nine received the correct text automatically. Fifteen additional exact corrections became available for manual review at a median of 1,099 ms from Stop. Of the 22 clean drafts, 16 received an accepted unchanged reply before the deadline. The 24 late results included six preserved controls and three unfixed drafts. Those nine unchanged replies produced no suggestion. No late edits were rejected, different from the target or lost to the three-second deadline. There were no provider errors.

The two foreground rejections concerned English number agreement and missing English words during a bilingual revision. The remaining missed fixes involved agreement. No late reply counted toward automatic success. The runner waited for the pending reply before moving to the next case. Separate offline tests exercise overlapping takes, cancellation, deletion, manual copying and dictionary substitutions.

## Prompt selection

The [first comparison](tuning.jsonl) used 56 familiar cases. The alternative labeled `review` matched the original prompt's 23 timely fixes and preserved one more clean message. It omitted a time-of-day qualifier in one late response. The check rejected the edit.

I then froze a third prompt, `minimal`, before writing [new material](../../../review.json). It emphasizes keeping fluent passages intact, editing agreement in each language and retaining questions after interruptions. Each of the 12 new English, Russian and bilingual drafts has a clean counterpart. Four extra controls cover choices and quoted speech. The [verification run](verification.jsonl) used those 28 cases for selection. The [regression run](regression.jsonl) used 96 familiar messages, including the 56 from the first comparison. These suites overlap and should be read separately.

| Suite and prompt | Fixed | Preserved | Missed | Other | Rejected | Timed out | Exact by 940 ms | Exact including late |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Tuning · baseline | 23 | 24 | 0 | 4 | 5 | 0 | 47/56 | 47/56 |
| Tuning · review | 23 | 25 | 1 | 1 | 5 | 1 | 48/56 | 48/56 |
| Verification · baseline | 6 | 14 | 1 | 2 | 2 | 4 | 20/28 | 23/28 |
| Verification · review | 7 | 15 | 1 | 0 | 2 | 3 | 22/28 | 25/28 |
| Verification · minimal | 7 | 15 | 0 | 0 | 1 | 5 | 22/28 | 26/28 |
| Regression · baseline | 40 | 41 | 0 | 4 | 8 | 3 | 81/96 | 84/96 |
| Regression · minimal | 42 | 44 | 1 | 0 | 7 | 2 | 86/96 | 87/96 |

Prompt comparisons used one live request per case and variant over a reused HTTPS connection. Case and within-case prompt order were randomized. Temperature was zero and reasoning was disabled. The deadline was applied to measured edit time plus 320 ms. Timed-out cases appear only in the timeout column until the final column. “Other” includes punctuation differences. No provider errors occurred. The same checks were used for all variants.

**Tradeoffs.** Including late replies, the selected prompt fixed 10 of 12 fresh drafts, preserved all 16 controls, missed one agreement error and had one correct edit rejected. The baseline fixed eight and preserved 15. Two baseline differences were harmless commas. In regression the selected prompt lost one previously successful wrong-alphabet repair because it omitted the required phonetic metadata. The app retained the original. Quoted corrections still triggered rejections. Neither suite establishes performance on real speech. These cases are now regression material.

**Validation.** A verified literal retraction can explain missing English words in mixed speech only when the spoken values occur in order, the intervening speech supports a correction and the surrounding tokens survive. This never generates text. Other checks still apply. Replaying all 388 recorded prompt replies with the previous check blocked two more distinct correct bilingual changes in the fresh suite and one in the regression suite. No incorrect edit gained acceptance in that replay. These few cases do not establish safety for arbitrary retractions.

The desktop presents only changed, checked replies, with dictionary substitutions applied. **Copy suggestion** is manual. The delivered text and the recognizer's original stay available until the history entry is removed or the app quits.

[How to reproduce](../../../README.md#dictation-length-and-prompt-comparisons) · [Benchmark](../../../../benchmark_lengths.py) · [Groq instructions](../../../../groq_editor.py)
