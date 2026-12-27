# Windows speech recognition decision

19 December 2026

Use GigaAM v4 E2E RNN-T INT8 locally for all Windows recognition. Keep Groq as the selected text editor on the tested PC. Other installations retain their editor preference and new installations still start with on-device cleanup. Groq receives text after Stop. Microphone audio stays on the PC.

## Evidence for the choice

One speaker recorded ten English, Russian and mixed clips. The original prompts differed from the recordings, so a listener wrote references from the audio before examining the paired GigaAM and Soniox v5 outputs. Each recognizer received the same audio. The comparison used 120 reference tokens, ignoring punctuation and case. Filler words, number spelling and ambiguous pronunciations can affect these counts.

| Recognizer | Raw word errors | Exact clips | Ready after Groq | Changed | Unchanged | Rejected | Timed out |
|---|---:|---:|---:|---:|---:|---:|---:|
| GigaAM v4 | 3 (2.50%) | 8 | 6 | 5 | 4 | 1 | 0 |
| Soniox v5 | 5 (4.17%) | 6 | 4 | 4 | 5 | 1 | 0 |
| Soniox v6 | 11 (9.17%) | 6 | 3 | 3 | 6 | 1 | 0 |
| Scribe v3 Live | 23 (19.17%) | 4 | 5 | 4 | 4 | 2 | 0 |

The original Groq pass used a simulated 320 ms recognition delay, the 940 ms Stop cutoff and the same dictionary. Identical transcripts shared one result, giving 34 requests for 40 outputs. “Ready” is a manual assessment of meaning, grammar, punctuation and requested layout. A changed reply can still be wrong. The raw scores and the final-message scores answer different questions.

GigaAM made the fewest word errors and produced the most usable final messages on this sample. Its broken sentence boundaries were easier for the editor to fix than a plausible substitution that changed a technical operation or who was giving an instruction. GigaAM also avoids per-minute recognition charges and remote audio processing. The [synthetic comparison](2026-12-19-asr.md) supports this choice but used different voices. The original commit/camera substitution did not recur in the ten recordings. These results do not establish a general ranking across speakers.

## Follow-up after editing changes

The editor now receives explicit formatting instructions and uncertainty qualifiers from the transcript. The validator accepts mechanical numbering when spoken item order, content and quantities match. The original remains available.

Replaying the same ten WAV files at speaking speed through the Windows recorder and Groq produced six successful edits, one incomplete edit, three unchanged replies, zero rejections and zero timeouts. Eight messages were ready by the same manual criteria. The list, paragraph break and corrected evening time all passed. A technical noise term remained wrong and a mixed-language reply still needed punctuation. Only GigaAM was retested with the revised editor.

From the last audio frame to a ready draft, median latency was 384.5 ms and maximum latency was 532 ms. All ten drafts were ready within one second. This excludes editor focus checks and paste. The recordings contain trailing silence, which can reduce measured latency after Stop.

Ten additional English and Russian text cases with a simulated 320 ms recognition delay yielded six successful edits (two lists, two paragraphs and two corrected times), four unchanged controls (ranks and alternatives), zero rejections and zero timeouts.

Keep personal WAVs, references and transcripts in the Git-ignored voice-samples folder. From the project root, run `.\evals\voice-samples.cmd --compare` to score recognition offline. Reconsider the choice if a larger set of natural dictations shows recurring meaning changes or missed latency targets.
