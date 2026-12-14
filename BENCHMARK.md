# Diktant local trials · 13 December 2026

## Automated baseline

Run `.\golden.cmd` for the [fixed cases](golden/README.md) and `.\golden.cmd --realtime` for Smart timing. This set contains 63 cases. No microphone is used. The audio is synthetic and bilingual clips switch voices. Results describe these inputs on this laptop. They cannot establish accuracy for spontaneous speech.

| Group | Result | What the check measures |
| --- | --- | --- |
| Text cleanup | 28/28 | Exact wording and formatting |
| Smart guards | 16/16 | Expected accept/reject decision |
| GigaAM v4 INT8 and rules | 12 matches, 1 allowed variant | Words, question endings and structure. The mixed roadmap phrase lost “the”. |
| Murmur LFM3 | 6/6 after checks | One grammar fix, four unchanged drafts and one blocked amount change |

The same 13 clips replayed at microphone speed returned within 1 s of Stop in all 13 cases. Median wait was 0.257 s and the maximum was 0.903 s. Eleven clips used fast cleanup alone. Smart rejected a plural change on the team clip. On the 21-second briefing it changed one block, left another unchanged and used the draft for a late reply. These timings are for the available Smart result.

Full edits had a median of 3.51 s on a six-case run through Ollama. A separate run measured 2.05 s. No full edit in either run finished within one second. The same six calls through a standalone Windows llama.cpp server took a median 2.12 s after warm-up, with identical outcomes. The [USB comparison](golden/README.md#comparing-an-android-device) exercises the same editor fixtures.

### POCO X7 Pro over USB

The phone ran Android 16 with 12 GB RAM. Both machines ran the same Murmur LFM3 Q4_0 weights with a 4,096-token context and CPU inference. Timings start after a warm-up and include the request and response. Android ran [llama.cpp b13171](https://github.com/ggml-org/llama.cpp/releases/tag/b13171) through a temporary USB forward. Windows used the llama.cpp server shipped with Ollama. The builds differ. These were short trials on a connected phone.

| Six fixed messages | Median full edit | Within 1 s |
| --- | ---: | ---: |
| Windows, Ollama, three threads | 1.827 s | 0/6 |
| Windows, standalone server, four threads | 1.645 s | 0/6 |
| POCO, three threads | 1.802 s | 0/6 |
| POCO, four threads on cores 4–7, first run | 1.389 s | 0/6 |
| POCO, same four cores, second run | 1.374 s | 0/6 |

Every run returned the six expected results after checks. Each required blocking the same incorrect amount. Additional full edits of the English team and briefing scripts took 1.79 and 3.03 s on the phone versus 1.97 and 3.39 s on the four-thread laptop. Both rewrites changed “features” to “feature” in the team case.

Both devices reached the Tailscale login page and coordination service. Windows also passed the UDP check. No signed-in tunnel was tested. The phone already had a VPN running and [Android allows only one active VPN service per profile](https://developer.android.com/develop/connectivity/vpn#service). Mobile data, a locked phone and sustained use remain untested. Keep the laptop independent. The small USB advantage alone does not justify adding a network dependency.

### Recognizer comparison

Both recognizers used three CPU threads and the same segmented audio. The error count includes number spelling differences such as “five” versus “5”. The allowed roadmap variant still incurs one word error. The batch timings exclude model startup and include processing the whole recording.

| INT8 model | Raw word errors | Accepted audio results | Batch total |
| --- | ---: | ---: | ---: |
| GigaAM v4 E2E RNN-T | 1/199 | 13/13 | 9.45 s |
| [Parakeet TDT 0.6B v3](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx) | 21/199 | 5/13 | 16.79 s |

Parakeet transcribed some English terms phonetically in Cyrillic and lost part of an English request. GigaAM stays the default. Both full-precision and INT8 GigaAM split a spoken amount into 15 000 and 700 when forced to cut at six seconds. Letting continuous speech run to 7.5 seconds before forcing a cut restored 15 700 and repaired the Node.js, Express and SQL phrase. The earlier, shorter pause-based cuts still apply.

The first tests caught a missing join after “is”, an unresolved recipient correction and two unsafe rewrite decisions. Smart replay also caught an unnecessary change from plural to singular. Smart now declines a rewrite whose only word change is adding or removing a final English “s” on a word of at least three letters. This conservative rule can reject valid grammar edits. Full polish remains available for review.

## Five-editor comparison

**Keep Murmur LFM3 in Smart.** Spokenly was quickest. LFM3 was the only one of these five to resolve both the time and recipient changes and fully repair the Russian agreement error. Its time correction lost some context and its amount error is a reason to keep the number check.

The nine texts covered a rescheduled meeting, a mixed-language email, UI feedback, a Russian developer introduction, a recipient correction, a negated payment instruction, a bilingual appointment change, Russian grammar and a choice between two times. Four came from the pasted transcripts and five were controls. Only text was replayed. The microphone recordings were unavailable.

| Editor on CPU | Median edit only | Within 1 s | Observations before Diktant checks |
| --- | ---: | ---: | --- |
| [Spokenly Cleanup 1 Q8_0](https://huggingface.co/spokenly/cleanup-1-gguf) | 1.94 s | 1/9 | Left the conflicting times, both recipients and the grammar error. Preserved the amount. |
| [Gemma 4 E2B](https://ollama.com/library/gemma4:e2b) | 3.98 s | 0/9 | Improved the English UI feedback. Kept both recipients and converted both proposed times to 24-hour notation. |
| [Girgur Cleanup 2B Q4_0](https://huggingface.co/freQuensy23/murmur-hebrew) | 4.37 s | 0/9 | Kept Helen alone and preserved the amount. Repeated the time correction and fixed only half the agreement error. |
| Murmur LFM3 1.7B Q4_0 | 5.11 s | 0/9 | Kept Helen alone and improved English fragments. Changed 15 700 to 17 700. |
| [Granite 4 3B](https://ollama.com/library/granite4:3b) | 8.03 s | 0/9 | Chose the right time and corrected agreement. Kept both recipients and turned a personal introduction into a numbered list. |

Ollama ran one model at a time after a warm-up, with three CPU threads, 4,096 tokens of context and temperature zero. The first pass bypassed the fast cleanup rules to expose each editor's own behavior. Spokenly used the plain two-line completion prompt from its model card. Girgur and LFM3 used the Murmur format. Granite and Gemma used the existing general editing prompt and examples. These are individual runs with variable system load, including model downloads during some runs. The nine Spokenly observations were selected from a longer run. Do not treat small timing differences as stable model rankings.

On the eight earlier microphone transcripts, Spokenly took a median 2.45 s to edit, with one result under a second. The five newer samples were longer. The first three were already Smart outputs, so they only show how Spokenly handles another pass over that text. It left the English introduction unchanged. It retained both console versions in the gaming example but left substantial sentence fragments.

**Follow-up with the updated application rules.** After all downloads finished, the same nine texts went through fast cleanup and then each of the two leading candidates. Median additional time was 2.57 s for Spokenly and 4.67 s for LFM3. Neither completed any of the nine edits within a second. The rules had already resolved the meeting time. Only LFM3 fixed the recipient and both agreement errors. Its rewrite of the developer introduction added JavaScript and Express from an ambiguous phrase, which now prompts review. The altered amount was again withheld.

### What happened in the longer microphone trial

Smart returned in 0.275, 0.316 and 0.909 s. The old counter included unchanged replies and counted only submitted blocks. The first Smart request timed out during a model reload and prompt processing. Switching between two and three CPU threads triggered reloads in Ollama. Both modes now use the same three-thread setting. A background socket timeout allows 20 s for a slow response while the independent Stop deadline still cuts off waiting at 0.90 s.

The full editor took 10.476 and 15.506 s. For the latter, Ollama logged 4.83 s processing the prompt and 10.63 s generating 129 tokens. On a replay LFM3 removed PS3 from a phrase that also mentioned PS5. The original does not clearly retract PS3. The check now points to the first mismatching token in the original without displaying a potentially wrong amount.

After the changes, a real-time replay concatenating the English recipient, product names, mixed message, Russian fillers and list samples with half-second silences yielded one changed block, one unchanged and one rejected. It selected Helen and formatted the three-item list, but a word in the English phrase was still transcribed in Cyrillic. The following manual edit request reused the loaded model. This synthetic replay had trailing silence and cannot predict live Stop latency.

## Second prototype

Smart is the new default. The first prototype's results below are retained for comparison. In eight live microphone takes, the median wait for a draft was 0.116 s and the median additional wait for editing was 3.22 s. Fast cleanup left all eight transcripts unchanged. The updated rules handle several of the observed false starts, fragment boundaries and time corrections.

### Same transcripts across models

These are median edit times from reprocessing the same eight texts locally. The first two results came from one session and the third from a later run. CPU load and model residency varied. The samples are too few to establish a general ranking.

| Murmur editor | Median | Observation |
| --- | ---: | --- |
| Qwen3.5 0.8B | 2.44 s | Left conflicting meeting times and some fragmented English. |
| LFM3 1.7B | 2.81 s | Selected the intended time and made the UI feedback more readable. Dropped some meeting context. |
| Qwen3.5 2B | 5.42 s | Preserved the amount in a separate control test. Left conflicting meeting times and changed who would make a UI improvement. |

The 2B model is installed as `diktant-murmur:2b` in Ollama for benchmarking. It was excluded from the app choices because it showed no consistent advantage.

### Why the last phrase uses rules

Even isolated final phrases took a median 2.23 s on LFM3 in a six-phrase test. In three follow-up calls Ollama spent around 1.4–1.5 s processing the prompt in each request despite the model already being loaded. A shorter prompt reduced some latencies but left the rejected time in a correction. Smart therefore schedules edits during speech and keeps completed results that pass validation. It reuses identical phrases within the current take and does not rely on inference prompt caching. A background edit count includes valid replies identical to the input.

Use the following command to replay the synthetic samples. An earlier experiment with longer segments caused more false language switches in Russian speech, so this version retains the six-second segment limit.

| Smart replay | Time after Stop | Result |
| --- | ---: | --- |
| Weekday correction | 0.442 s | Rules selected Saturday |
| Three-item Russian prompt | 0.248 s | Rules produced three numbered items |
| Mixed-language message | 0.319 s | English phrase retained except for “the” |
| Two-minute compilation | 0.152 s | One of four background edits used. Some English words were lost and a recipient correction remained unresolved. |

These are individual replay observations, excluding startup. Different pause patterns and system load change latency. The two-minute file repeats material, and its mixed-language clip uses a different audio splice than the short test. Low latency here measures draft availability. A full rewrite still takes seconds. In an independent test, Polished mode resolved the English recipient correction to Helen alone in 3.33 seconds of editing.

```powershell
.\diktant.cmd --mode smart --realtime --wav .bench\time16.wav .bench\prompt16.wav .bench\balanced16.wav .bench\long12016.wav
```

## Original prototype

**Recommendation**  
Use GigaAM and fast cleanup for the first microphone trial. Keep the local rewrite available for comparison. The one-second target looks plausible for a first draft. Reliable, polished output in that time remains unproven.

## What ran

Windows 11, Core i7-1165G7, 32 GB RAM, three inference threads, GigaAM v4 E2E RNN-T INT8 on CPU. The model was loaded once before each series. Speech came from Piper in Russian and Windows speech synthesis in English. The mixed sample splices two different voices. The long tests repeat short samples. This tests the pipeline and gives limited evidence about recognition accuracy with a real speaker.

The table gives one observation per sample, in seconds. A and B used real-time replay in 20 ms frames. Their times start when the final frame arrives. C was measured separately on the same short files with Ollama and Qwen3 1.7B. Its column shows only the additional editing time, including model loading if needed. No live microphone input or system-wide pasting was tested.

| Sample | Audio | A · recognition | B · including rules | C · additional editing |
| --- | ---: | ---: | ---: | ---: |
| Russian weekday correction | 4.78 | 0.472 | 0.479 | 6.716 |
| Russian fillers | 11.28 | 0.344 | 0.344 | — |
| Three-item Russian prompt | 12.10 | 0.306 | 0.307 | 6.076 |
| Mixed Russian and English, volume balanced | 5.28 | 0.514 | 0.515 | 1.949 |
| English recipient correction | 5.98 | 0.250 | 0.250 | 1.771 |
| Product names | 5.18 | 0.439 | 0.439 | — |
| Repeated messages | 120.00 | 0.129 | 0.130 | — |

Most of the work on longer clips finished during replay. The two-minute sample required 18.225 seconds of recognition across 29 segments. The final delay depends on where the speaker stops relative to the last segment. An earlier run under heavy CPU load with longer segments took up to 1.26 seconds for short messages and 1.99 seconds for two minutes. Both load and segmentation changed between runs.

The real-time run peaked at 391 MiB in Diktant. Average CPU per clip was 1.8–2.5% of the machine across the whole recording and recognition interval. The Ollama model used about 1.9 GB separately when loaded. A five-minute file processed in batch took 21.41 seconds total and peaked at 401 MiB in Diktant. Batch timing measures throughput only.

## What mattered more than speed

- **Corrections.** GigaAM returned “Давай встретимся в пятницу. Ой, нет, в субботу в 3 часа.” B kept only Saturday. In English, the speaker changed the recipient from Alex to Helen. Qwen produced two instructions, one for each recipient. The prototype flags the correction for review.
- **Language mixing.** The balanced sample kept “new product roadmap” inside the Russian sentence and lost “the”. Another splice lost the entire English phrase. In an all-Russian clip the recognizer spelled «прототип» as “prototype”. Try these cases in your own voice.
- **Structure.** B formatted the three-part prompt correctly. C returned the prompt with the spoken ordinal words still in it.

The generated test WAVs and logs live in the ignored local `.bench` folder. Replay examples from this machine with the following command.

```powershell
.\diktant.cmd --wav .bench\time16.wav .bench\balanced16.wav .bench\english16.wav .bench\prompt16.wav --realtime --compare
```

## Local editor comparison

**Try Murmur LFM3 when quality matters and use B when speed matters.** Among the five editors below, only LFM3 resolved the Alex-to-Helen correction, formatted the three-part prompt and fixed both Russian grammar errors. Every general or dictation-tuned language model exceeded one second on most examples. No model earned an automatic switch for every message.

Each model saw the same 12 short transcripts, once per model after a separate warm-up. Four came from the earlier recognition trial. The remaining eight probe restarts, names, language switching, negation, money, agreement, questions and clean text. Times measure editing alone. They exclude speech recognition, loading and user input. CPU load varied, so these are observations from one laptop, not stable speed rankings.

| Model | Median edit | Nonempty edits within 1 s | Observations |
| --- | ---: | ---: | --- |
| [SAGE RU dictation](https://huggingface.co/davnozdubv/sage-ru-dictation-onnx) | 0.52 s | 10/12 | Left the weekday correction, fillers and list unchanged. Replaced an English U with Cyrillic У. |
| Murmur Qwen3.5 0.8B | 1.22 s | 2/12 | Correctly formatted the list and weekday. Kept both recipients. One additional subsecond response was empty. |
| Qwen3 1.7B, original | 1.77 s | 0/12 | Preserved the mixed-language deadline. Kept both recipients and missed the list and grammar edits. |
| Murmur LFM3 1.7B | 2.76 s | 0/12 | Best overall for corrections and formatting. Changed 15 700 to 17 700 in one example. |
| [Qwen3.5 0.8B, stock](https://ollama.com/library/qwen3.5:0.8b) | 3.60 s | 0/12 | Translated the product phrase and changed 6 p.m. to 20:00. Copied an unrelated example into a prompt. |

Medians include all response times, including the empty reply. An additional Murmur 0.8B run with a busier CPU had a 1.99 s median. Stock Qwen3.5 was also measured under high load. SAGE used ONNX Runtime. Ollama ran the other models with three threads and thinking disabled. The two stock models used Diktant's existing chat examples. The [Murmur](https://github.com/freQuensy23-coder/murmur) variants used the project's transcript format with Diktant's instructions and empty screen context. All models received the same product-name normalization.

The two Murmur variants are available with `--editor lfm3` and `--editor murmur`. The built-in comparison now withholds an edit with changed digits. Replaying the amount example confirmed it catches LFM3's error. It also ignores consecutive list markers so the three-item prompt still appears. This check is limited to digits and cannot establish that the text means the same thing.

To reproduce the end-to-end English correction and Russian list tests on this machine, run the following command and repeat with `murmur` or `qwen`.

```powershell
.\diktant.cmd --editor lfm3 --compare --wav .bench\english16.wav .bench\prompt16.wav .bench\balanced16.wav
```
