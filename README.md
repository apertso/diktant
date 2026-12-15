# Diktant

Russian and English dictation for [Android](android/README.md) and Windows. Speech recognition runs on the device. The Windows app can polish text locally with Ollama or in the cloud with Groq. On the POCO, choose **Set up floating mic** to dictate directly into text fields. **Record → Stop → Copy** and optional **Polish** remain available inside Diktant.

## Windows desktop

Open **Diktant** from the Desktop or Start menu. Wait for **Ready**, then click a text field in another app. By default, a thin graphite bar sits just above the center of the taskbar. Hover to reveal the microphone. The bar shows a waveform while you speak. Closing Home keeps Diktant in the system tray.

Drag the bar to move it. Release to snap to the highlighted **left**, **bottom** or **right** edge, or press **Esc** to keep the previous position. Diktant remembers the edge, follows the pointer between monitors and keeps the taskbar clear. A previously saved top position moves to the bottom.

| Action | How |
| --- | --- |
| Push to talk | Hold **Ctrl + Win**, speak, then release to insert. |
| Hands-free | Click the bar or tap the shortcut. Click the waveform or tap the shortcut again to finish. |
| Discard | Right-click the waveform or press **Esc** during dictation. |
| Recover a draft | Open **Home → Recent dictations**. Copy the formatted text or use **… → Copy original**. |
| Practice | Choose **Start dictation** on Home. The draft stays there for review. |
| Customize | Use **Dictionary** for phrase replacements and **Settings** for the shortcut, microphone, cleanup and bar visibility. |
| Exit | Right-click the tray icon and choose **Quit Diktant**. |

**Settings → Start with Windows** launches Diktant in the system tray when you sign in. The floating bar follows your visibility setting. Open Diktant from the tray, Start menu or Desktop to see Home. Switching this off removes Diktant’s shortcut from your Windows Startup folder. It only affects your account.

**Settings → Prepare microphone for faster starts** is on by default. It opens the input device while leaving the stream stopped until you start dictation. It keeps no audio from before activation. Switch it off to close the device between takes. This may add a delay to the first word.

Both languages work in one take. Try “First list, second list, third list.” Recording stops after five minutes. Diktant monitors the destination while recording and checks its Windows accessibility identity before pasting. It skips recognized password fields. If the editor changes, is inaccessible, or has no supported input control, recover the draft from Home. Some custom or elevated apps may ignore paste. Diktant never presses Enter or Send.

### Text cleanup

Choose **Settings → Text cleanup** for the next recording. Both editors polish the full message after Stop. **On-device AI** is the default. Windows keeps existing Ollama and Groq selections. Earlier Smart, Instant and Gemini selections switch to **On-device AI**. Saved API keys stay intact.

| Windows setting | How it works | [Terminal mode](#modes) |
| --- | --- | --- |
| **On-device AI** | Ollama uses Gemma 4 E2B for everyday dictation in both languages and Murmur LFM3 for likely self-corrections in Russian or mixed speech. Allow a few seconds, especially when loading a model. | `polished` |
| **Groq (cloud)** | Sends the original transcript to Groq after Stop for one edit with Qwen 3.8 27B. Targets one second from Stop and keeps the original transcript if needed. | `groq` |

Ollama needs the local service and the corresponding [editor models](#terminal-setup-on-another-windows-machine). If an edit changes your meaning, **Copy original** gives you the recognizer’s text.

If you change your mind mid-sentence, the local editor can keep the final choice. For a number correction, Diktant checks that the replacement was spoken later, that the other numbers remain in order and that the surrounding details survived. It can verify one such change at a time. Ambiguous speech or several corrections in a row can leave the draft unchanged.

If a Gemma rewrite fails a check, the editor tries one lighter edit of the same cleaned draft. For possible number corrections, LFM3 first sees pauses in place of automatic sentence breaks. If that edit fails a check, LFM3 gets one retry with the punctuated draft. Both attempts share a 20-second limit. If neither passes, the editor is unavailable, time runs out or the draft exceeds 3,500 characters, Diktant keeps the cleaned draft. **Home → Recent dictations** shows the reason under that draft until you delete it or quit. The reason stays out of the pasted text. Press **Esc** while waiting to discard the take.

Checks cover changes to questions, digits, uncertainty, offers of help and who was asked to do something. They can miss changes in meaning. For Job Tracker dictation, cleanup recognizes “Needs Verification” in vacancy status phrases and checks that a rewrite keeps the status and Intake reference. Review unfamiliar names and ambiguous speech before sending.

### Optional Groq editing

1. Select **Settings → Text cleanup → Groq (cloud)**. The sidebar shows **Groq · Cloud**. Selecting **On-device AI** keeps text on your device even when a key is available.
2. Open [Get API key](https://console.groq.com/keys), paste your key into the masked field and choose **Save key**. Diktant uses **Diktant/Groq** in Windows Credential Manager. If no key is saved, it checks `GROQ_API_KEY` in the environment. Restart Diktant after changing Windows environment variables.
3. Dictate as usual. **Recent dictations** shows whether Groq edited the transcript, returned no changes or Diktant kept the draft after a problem. The times show the wait from Stop to the local draft and the remaining time spent editing. **… → Copy original** gives you the recognizer’s text before cleanup. Switch to **On-device AI** to stop sending text while keeping the key. **Remove** deletes the saved key and selects **On-device AI**.

After Stop, the desktop app can open the connection to Groq while local recognition finishes. Groq receives the editing instructions and two views of the current dictation in one request. One is the original transcript. The other shows the same words in lowercase with sentence punctuation removed to reduce errors from pauses. The model interprets corrections and joins fragments. Local checks can reject the edit. They never rewrite it. Audio, history and dictionary entries stay local. Dictionary replacements run after the edit. API charges may apply. **Esc** discards the result but cannot retract a request already sent.

Diktant makes at most one request with reasoning disabled. The deadline for automatic editing is 940 ms after Stop, including time spent finishing speech recognition. If the time is up, the key is missing, the request fails, a check rejects the edit or the draft exceeds 3,500 characters, Diktant keeps the original transcript. Your dictionary still applies to the result. Speech recognition itself and insertion into another app can take longer than one second.

**Late edits on Windows.** If the request is already in progress, the desktop app can use its reply for up to three seconds from Stop. Open **Home → Recent dictations** to review a checked **Groq suggestion** under the draft. Choose **Copy suggestion** to copy it. A late reply never overwrites inserted text or changes the clipboard on its own. The usual copy button still copies the delivered draft. Deleting the entry drops its pending suggestion. The terminal keeps the original 940 ms cutoff.

### Clipboard and history

Automatic insertion briefly uses the Windows clipboard and restores its previous supported contents if no newer copy has replaced them. Diktant requests [exclusion from Windows clipboard history and sync](https://learn.microsoft.com/en-us/windows/win32/dataxchg/clipboard-formats). Third-party clipboard utilities may still see the text. A manual Copy is an ordinary clipboard action. Home keeps up to 40 recent dictations in memory until you delete them or quit. Settings, the floating bar position, dictionary entries and any saved Groq or Gemini keys persist.

### Windows desktop setup

For a new checkout on Windows, run from the project directory with Python 3.11 and uv. Keep this folder in place because the shortcuts use its virtual environment. The installer creates per-user shortcuts without adding a startup task.

```powershell
uv venv --python 3.11 .venv
uv pip install -r requirements-windows.txt
.\diktant.cmd --setup
.\install-desktop.ps1
.\.venv\Scripts\pythonw.exe .\diktant_desktop.pyw
```

For an existing environment, skip creating the environment and downloading the model if already installed. For local polishing, [set up Ollama and its editor models](#terminal-setup-on-another-windows-machine). For troubleshooting, use `.\.venv\Scripts\python.exe .\diktant_desktop.pyw` after quitting Diktant.

The optional desktop integration check runs with `.\.venv\Scripts\python.exe -m desktop.smoke`. Quit Diktant first so the shortcut is available. Leave the desktop idle during the check. It focuses a disposable test window and temporarily replaces the clipboard. It uses synthetic speech, exercises cross-process insertion and verifies clipboard restoration, field switching, password exclusion and cancellation.

[Read the automated results](BENCHMARK.md) for timings and examples of mistakes.

## Automatic regression checks

Run `.\golden.cmd` to check cleanup, safety rules, recorded test clips and the local Murmur LFM3 editor. No microphone, manual dictation, phone or cloud account is needed. The test data is in [golden](golden/README.md).

Run `.\.venv\Scripts\python.exe benchmark_editors.py` to [compare whole-message editors](golden/README.md#comparing-whole-message-editors) on fixed transcripts. See the [results and routing decisions](golden/results/README.md) before changing an editor or its prompt.

| Command | Scope |
| --- | --- |
| `.\golden.cmd --text-only` | Exact formatting and accept/reject tests without loading models |
| `.\golden.cmd --audio-only` | Synthetic Russian, English and mixed audio with GigaAM and fast cleanup |
| `.\golden.cmd --editor-only` | Six fixed messages with local LFM3, including guarded fallback |
| `.\golden.cmd --revisions` | Russian and English self-corrections and unchanged controls with the Windows on-device editors |
| `.\golden.cmd --realtime` | Smart at microphone speed, including the one-second Stop target |
| `.\.venv\Scripts\python.exe -m unittest -q` | Unit tests, including the text fixtures and audio inventory |

## Terminal mode

Run from the project directory in PowerShell. This laptop already has the environment and models.

```powershell
.\diktant.cmd
```

1. Wait for the model to load. Press **Enter** to start and speak after the recording indicator appears.
2. Press **Enter** to stop or **Esc** to discard. Recording stops automatically at five minutes.
3. Read the result. Enter **R** for the original or **P** for a full rewrite. Use **I** if you already spoke an editing instruction in the same take. Confirm each command with **Enter**.
4. Press **Enter** again for another take or type **Q** and press **Enter** to exit. The same key positions work with a Russian layout.

### Modes

| PowerShell command | What happens |
| --- | --- |
| `.\diktant.cmd` or `.\diktant.cmd --mode smart` | LFM3 can edit complete phrases during speech. Short messages and unfinished phrases get fast cleanup. |
| `.\diktant.cmd --mode instant` | Recognition and local rules only. No Ollama request unless you explicitly request an edit. |
| `.\diktant.cmd --mode polished` | Show a draft, then run the same whole-message editor and checks as **On-device AI** on Windows. Allow several seconds. |
| `.\diktant.cmd --mode groq` | Use the [Groq editor](#optional-groq-editing) for live dictation, **P** and WAV playback. Terminal installations without pywin32 use `GROQ_API_KEY`. |
| `.\diktant.cmd --mode gemini` | Send the cleaned draft to Google for [Gemini editing](#optional-gemini-editing), including when using **P** or replaying WAV files. Available only in the terminal. |
| `.\diktant.cmd --mode instruction` | Speak a draft, say “instruction” or “инструкция”, then give a direction. Qwen3 1.7B rewrites the draft. |
| `.\diktant.cmd --compare` | Print A, B and C with timings and resource measurements. |

For example, try “Can we meet on Tuesday? Instruction, make it more formal.” The direction can be in Russian even if the draft is in English. A few common trailing directions work without the marker. When Diktant cannot identify the instruction, it keeps the original. This mode only generates text. It never takes external actions.

Smart groups short speech segments so the editor can see both sides of a pause. It waits for background work only until 0.90 seconds after Stop. Recognition itself can take longer. The last unfinished phrase gets fast cleanup. For a mid-sentence correction, Smart can revisit the previous phrase. More distant context can still be lost.

The fraction counts submitted blocks where an accepted edit changed the draft. The other results show up as **unchanged**, **rejected** by a check, **late** at the deadline, or **failed** during processing. A count of 2/2 covers two submitted blocks. Other parts of the take may have used only the rules. Press **P** then **Enter** to edit the full message.

### Optional Gemini editing

The terminal command `.\diktant.cmd --mode gemini` uses Gemini 3.5 Flash-Lite. It checks for an existing **Diktant/Gemini** key in Windows Credential Manager, then checks `GEMINI_API_KEY`. Terminal installations without pywin32 use the environment variable. You can manage a previously saved key in Windows Credential Manager.

The request contains editing instructions and the current cleaned text. Audio stays local. Google may use free-tier content to improve its products, and paid usage can incur charges. Check [Google’s pricing and data use](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.5-flash-lite) before dictating sensitive information.

Diktant allows up to 8 seconds for one Gemini request. A missing key, network or API error, incomplete response or failed rewrite check triggers full-message editing through Ollama on the same cleaned draft. All editing shares a 20-second limit. If local editing also fails, Diktant keeps the cleaned draft. Messages over 3,500 characters skip both editors.

### Choose the local editor

Smart and comparison C default to LFM3. Polished and **P** use Gemma by default. Russian or mixed messages with a likely self-correction go to LFM3. Each message uses one model, including any retry. An explicit `--editor` overrides both defaults. The following models are installed on this laptop. Restart the terminal app to change editors. Instruction always uses Qwen3 1.7B because the dictation models tend to retain spoken directions in the message.

| PowerShell command | Editor | When to try it |
| --- | --- | --- |
| `.\diktant.cmd --editor lfm3` | Murmur LFM3 1.7B | Default for Smart and comparison C. Useful for Russian restarts. |
| `.\diktant.cmd --editor spokenly --compare` | Spokenly Cleanup 1 | Fastest in the latest comparison. Often keeps false starts and sentence fragments. |
| `.\diktant.cmd --editor girgur --compare` | Girgur Cleanup 2B | Bilingual comparison. Corrected the recipient but left conflicting times. |
| `.\diktant.cmd --editor granite --compare` | Granite 4 3B | Slow. Selected the right meeting time but kept both recipients. |
| `.\diktant.cmd --editor gemma --compare` | Gemma 4 E2B | Default for ordinary whole messages in both languages. |
| `.\diktant.cmd --editor murmur` | Murmur Qwen3.5 0.8B | Smaller, faster dictation model. Less reliable on corrections. |
| `.\diktant.cmd --editor qwen` | Qwen3 1.7B | Original comparison baseline. |

Use `--compare` to see the raw text, the rules and one full edit of the same take. Omit it to use the chosen model in Smart mode. The [latest measurements](BENCHMARK.md#five-editor-comparison) include editing time and the main errors.

Use `.\diktant.cmd --devices` to list microphones. The default has an asterisk. Use `.\diktant.cmd --device 1` to select input 1, replacing the number as needed. Choose an MME input if another driver rejects 16 kHz mono. The terminal must have focus for the controls.

## Scope and requirements

| Area | Target |
| --- | --- |
| Audience | Personal use initially. Keep a possible open-source release in mind. |
| Platform | Windows first. macOS later. |
| Speech | Russian and English in the same sentence. Preserve technical terms and the original language of each phrase. |
| Use | Telegram and other chats, ChatGPT, Claude, Codex prompts, email, notes and occasional code comments. Code generation is outside scope. |
| Duration | Mostly short messages, often up to two minutes, occasionally up to five. |
| Output | Concise, polished writing. Remove fillers, restarts and superseded choices. Correct grammar and punctuation. Format paragraphs and lists. Preserve names, dates, numbers, uncertainty and intent. |
| Responsiveness | Aim for a finished result within one second of stopping. Keep other applications responsive. Measure resource use without a fixed RAM cap. |
| Cost and privacy | Local by default. Optional Groq and Gemini editing each require a separate API key. |

The terminal interface stays in its own window. Use the desktop client above for the floating waveform, push-to-talk and insertion at the cursor.

## What to compare

- **A** uses GigaAM v4 RNN-T with its formatted output, including learned punctuation and capitalization. It runs on CPU using an [INT8 ONNX export](https://huggingface.co/istupakov/gigaam-v4-onnx). WebRTC detects pauses. The app transcribes short segments on a background worker while you speak. At 7.5 seconds of continuous speech it selects a quiet point in the preceding three seconds. Forced cuts can split a word or create false sentence boundaries.
- **B** applies local rules to A. These cover a few fillers and restarts, explicit time or weekday corrections in Russian, selected product names, explicit paragraph cues and ordered list markers. Common Cyrillic pronunciations of Angular, React, Node.js, SQL and PostgreSQL are normalized. Ambiguous fragments such as “JAS” are left for review.
- **C** asks the selected model to rewrite the fast draft. It may translate text, choose the wrong recipient, omit details or return the original unchanged. Diktant checks digits against the original and recognized time corrections, ignoring consecutive numbered list markers. The warning points to the first mismatch in the original. It can reject legitimate edits. Changes to known technical names are flagged in full edits and rejected in Smart. These checks cannot catch every change to numbers written in words, negations or meaning. Review each result.

Diktant holds the recording in memory and writes no audio or transcript files. Text remains visible in terminal scrollback. Recognition runs with the Hugging Face client in offline mode. Local model edits use Ollama at `127.0.0.1:11434`. Smart may send phrases to that local process before you stop or discard a take. It reuses identical phrase results within a single recording. Only setup needs model downloads. Ollama can keep the model loaded for five minutes after a request.

## A quick personal test

Use the same microphone and normal speaking speed throughout. For each take, note which result you would actually send, what you would correct, and whether it met the one-second target.

| Say this or something similar | Check |
| --- | --- |
| Давай созвонимся в пятницу, ой нет, в субботу в три часа. | Only Saturday remains in the edit. The time stays the same. |
| Отправь, пожалуйста, the new product roadmap в Telegram до шести вечера. | The English phrase and deadline survive intact. |
| Please send the draft to Alex. Actually, send it to Helen on Friday. | Only Helen receives the draft. |
| Составь письмо. Во-первых, напомни про встречу. Во-вторых, попроси прислать отчёт. | The prompt stays a prompt and both steps appear. |
| A natural two-minute prompt with pauses, names, product terms and a correction near the end | No missing middle section, repeated text or lost correction. |

For a useful first sample, try ten short messages and two long prompts. Count a semantic change as a failure even if the sentence sounds better. A one-second fast draft and a later rewrite count as two separate outcomes.

## Understanding timings

A and B show elapsed time from Stop to available text. Startup is separate. ASR work sums the recognizer calls, including work done during speech. C shows the extra generation time and the sum of B and C, excluding any time spent deciding to press P. CPU is Diktant process time divided by total logical CPU capacity over the recording and recognition interval. RAM and peak working set describe the Diktant process on Windows. The separate Ollama runner is excluded. Use `ollama ps` to see its allocation.

To compare recordings without activating a microphone, pass one or more local 16 kHz mono PCM16 WAV files. Real-time replay feeds audio at recording speed without playing sound. With `--realtime` omitted, A and B report total file processing time.

```powershell
ffmpeg -i input.wav -ac 1 -ar 16000 -c:a pcm_s16le sample.wav
.\diktant.cmd --wav sample.wav --realtime --compare
```

## Terminal setup on another Windows machine

Use Python 3.11 and uv. All Python dependencies install in the project environment. The ASR model revision is pinned in `speech.py`.

```powershell
uv venv --python 3.11 .venv
uv pip install -r requirements.txt
.\diktant.cmd --setup
.\.venv\Scripts\python.exe -m unittest -v
```

For local editing, start Ollama and install the LFM3 model below. For Windows On-device AI and terminal Polished mode, also run `ollama pull gemma4:e2b`, including for Russian. For Instruction or the original Qwen editor, run `ollama pull qwen3:1.7b`. Instant works without Ollama.

To install either optional Murmur editor on another machine, download its Q4_0 GGUF from the [tested model revision](https://huggingface.co/satoshiNakomoroReal/murmur-cleanup/tree/4568426cc5992d3a4b2b307f7f4760db45ac1d52). From the folder containing the downloaded file, run the matching pair of PowerShell commands. Ollama must be running locally.

```powershell
# LFM3
'FROM ./murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf' | Set-Content -Encoding ascii Modelfile.lfm3
ollama create diktant-murmur:lfm3 -f Modelfile.lfm3

# Qwen3.5
'FROM ./murmur-qwen3.5-0.8b-q08-lora-Q4_0.gguf' | Set-Content -Encoding ascii Modelfile.q08
ollama create diktant-murmur:0.8b -f Modelfile.q08
```

For the optional comparison models, download [Spokenly Cleanup 1 Q8_0](https://huggingface.co/spokenly/cleanup-1-gguf/tree/79936c95e5c0ea9162ae7a435e64cb3127020e36) or [Girgur Cleanup Q4_0](https://huggingface.co/freQuensy23/murmur-hebrew/tree/c9c8bf941fec68f808bcad0c9fb48d39b0af6a9f) and use the matching commands in that folder. Granite and Gemma are available directly through Ollama. Only install models you plan to use.

```powershell
'FROM ./cleanup-1-q8_0.gguf' | Set-Content -Encoding ascii Modelfile.spokenly
ollama create diktant-spokenly:cleanup1 -f Modelfile.spokenly

'FROM ./girgur-cleanup-qwen3.5-2b-Q4_0.gguf' | Set-Content -Encoding ascii Modelfile.girgur
ollama create diktant-girgur:2b -f Modelfile.girgur

ollama pull granite4:3b
ollama pull gemma4:e2b
```
