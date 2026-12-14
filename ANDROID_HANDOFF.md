# Diktant · Android first

**Update, 13 December 2026** — Installed and launched on the POCO X7 Pro. See [Android setup and measurements](android/README.md) for the current state. The original brief below predates the first build.

## My request for this session

Okay let's optimize and create an Android application and install it on my Android phone. Just a basic application that I can use for my purposes. I will be the first user, the first tester of this solution. Let's even start with Android.

Work in `C:\Users\artur\Projects\diktant`. Please implement the app, build a debug APK, install it on my POCO X7 Pro over USB, launch it and verify it on the phone. You have my permission to install and update this prototype on that device. Preserve existing app data. If Android needs my approval on the phone, tell me exactly what to tap and continue other work in the meantime.

## What I want to use

I frequently switch between Russian and English within one sentence. I dictate Telegram messages, prompts for ChatGPT, Claude and Codex, emails, and notes. Most recordings are short, usually under two minutes and occasionally up to five. I want a local, private alternative to Wispr Flow that works after I disconnect the cable, with the laptop off and my existing VPN still running.

Start with a small standalone app. My suggested first workflow is to tap Record, see a timer and microphone activity, tap Stop, review or edit the text, then tap Copy and paste it into another app. Include Cancel, a clear way to start again, and useful feedback when the microphone or model is unavailable. Use a simple, original interface inspired by Wispr's ease of use. Keep the text readable and easy to recover if an edit goes wrong. A keyboard or system-wide dictation can come later.

Aim for a usable draft within one second of Stop. Keep the interface responsive. I care about punctuation, removing fillers and repetitions, resolving explicit self-corrections, grammar, paragraphs, lists and technical vocabulary. Preserve intent, names, figures, uncertainty, negation, and each phrase's language. Dictated questions should remain questions. Never send messages automatically. Keep recordings in memory where practical and avoid logging personal dictation.

## Build on the existing work

The current app is a Windows Python prototype. Read [README.md](README.md), [BENCHMARK.md](BENCHMARK.md) and [the golden test guide](golden/README.md). Inspect `speech.py`, `editing.py`, `smart.py` and `golden.py`. Keep Windows working. A native Kotlin app in `android/` with Jetpack Compose is a reasonable starting point. Use a different implementation if it makes the offline speech pipeline more reliable.

1. **Get dictation working on the phone first.** Start with GigaAM v4 E2E RNN-T INT8. The pinned ONNX export and preprocessing reference are in `speech.py` and the installed `onnx_asr` package. Look for cached models under `%USERPROFILE%\.cache\huggingface\hub`. Validate the frontend, decoder, tokenizer and punctuation on one fixed WAV before optimizing. The existing recognizer uses 16 kHz mono PCM16, pause detection and a 7.5-second limit per continuous segment. A six-second forced cut previously broke a spoken amount. Process completed phrases while I speak.
2. **Make a fast draft available independently.** Port the useful cleanup and validation rules. Ship a usable Record → Stop → Copy workflow even if full rewriting takes longer. Provision the models during setup so ordinary use requires no server, account, subscription or internet access. Check that the installed app can find its own model files after a cold launch.
3. **Add optional local Polish.** Use the dictation-tuned Murmur LFM3 1.7B Q4_0 model and its exact prompt from `editing.py`. See [the editor setup](golden/README.md#comparing-an-android-device) for the model link and checksum. Keep the original and make it easy to restore. Never overwrite manual edits with a late result. If speech recognition and editing compete for memory or CPU, prioritize the draft and load the editor on demand.

## Evidence from the phone

The POCO X7 Pro has 12 GB RAM and ran Android 16, ARM64. A temporary llama.cpp server on the phone ran the six editor tests in a median 1.37–1.39 seconds with four performance cores. This measured warm text editing over USB. **Microphone capture, GigaAM and the complete Android app have yet to be verified on this phone.** The temporary server and model were removed. The Windows SDK, NDK, JDK and ADB were available in the previous session. Check the current device connection with `adb devices -l`.

Keep the phone independent. We postponed sharing compute across the internet. Android already has an active VPN, and the USB speed advantage was modest. Leave the existing VPN and networking settings alone.

## Verify before handing it to me

Use the 63 existing golden cases as the baseline. They cover 28 text cleanups, 16 rewrite decisions, 13 synthetic WAVs and six model edits. Run the relevant cases through the actual Android code and automate repeatable checks. Keep the expected data independent of the model output. In particular, verify that 15 700 never becomes 17 700, corrections preserve the intended recipient, and technical phrases stay in their original language.

Measure cold startup separately from Stop-to-draft time and full editing time. Check a longer recording, cancellation, copying, a second take, and relaunch. Avoid requiring me to repeat dictation for every change. I will judge how the app feels with my own voice once the automated checks are done.

Finish with the installed build status, the APK path, brief usage instructions, measured results, any remaining limitations and the next improvement you recommend. Update the project notes so the next session can reproduce the build and tests.
