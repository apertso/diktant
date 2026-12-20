# Diktant

Diktant recognizes Russian and English locally, including both languages in one sentence. Windows and Android work offline after setup. [Diktant Lite](#diktant-lite) is planned.

## Dictation and privacy

- Capture only after activation, for up to five minutes. Aim for a usable draft within one second of Stop.
- Keep the original recoverable. Cleanup can resolve self-corrections but must preserve separate requests, intent, uncertainty, names, figures and language switches. Apply the dictionary once, after editing.
- Cloud editing requires explicit selection. Send only the current text and editing instructions. Keep audio, history and dictionaries local. Groq’s 940 ms deadline includes recognition after Stop. Late suggestions are for manual review only.
- Insert once into the original field. If focus changes or the target is sensitive or uncertain, offer Copy. Never submit messages or overwrite a newer clipboard.
- History stays in memory. The Windows desktop can retain up to 40 WAVs across restarts for troubleshooting. Saving is opt-in. Anyone with access to `%LOCALAPPDATA%\Diktant\Recordings` can listen. Failed insertion still saves audio. Cancellation saves nothing. Deleting an entry deletes its WAV. Quitting or disabling saving leaves existing files intact.

## Current apps

**Windows** uses on-device editing by default. A saved credential takes precedence over the environment. Removing the saved Groq key restores local editing. Check readiness with `.\diktant.cmd --status` without reading transcripts. Recover drafts in **Home → Recent dictations**.

From the project root in PowerShell, with Python 3.11 and uv, install the current desktop with these commands.

```powershell
uv venv --python 3.11 .venv
uv pip install -r requirements-windows.txt
.\diktant.cmd --setup
.\install-desktop.ps1
```

Local cleanup uses Ollama with `gemma4:e2b` and `diktant-murmur:lfm3`, built from the same [Murmur GGUF](android/device.py) used on Android. For offline replay, convert audio with `ffmpeg -i input.wav -ac 1 -ar 16000 -c:a pcm_s16le sample.wav`. Keep personal samples outside [shared fixtures](golden/).

**Android** targets the POCO X7 Pro. Standalone use needs microphone permission. The optional Android 13+ Accessibility mic commits through the original keyboard connection without reading surrounding text or using the clipboard. Moving the cursor cancels recording. **Last dictation** recovers the draft.

USB setup needs both cached models, JDK 21, SDK 36, NDK 29.0.14033849, `ANDROID_HOME` and one authorized phone. Keep its signing key. Omit `provision` for updates with intact models.

```powershell
.\android\setup.ps1
.\android\native.ps1
.\android\gradlew.bat -p android :app:assembleDebug
.\.venv\Scripts\python.exe android/device.py install provision launch
```

## Diktant Lite

**Architecture.** Share one Rust core for speech, editing, downloads, key sync and updates. RTen runs the [GigaAM v4 INT8 graphs](lite/gigaam-v4.json) without shipping ONNX Runtime. Windows x64 calls Rust directly via a Win32 host. Generate Swift and Kotlin bindings with UniFFI for AppKit on Apple silicon macOS 14+ and Android ARM64. Native hosts handle capture, permissions, insertion, protected storage and installation.

**Compatibility.** Windows Lite coexists with the Python desktop and keeps separate settings and credentials. Desktop Lite defaults to raw dictation with optional Ollama or Groq editing. Keep audio and drafts in memory. Upgrade Android in place, preserving USB setup and the floating mic. Check RTen accuracy and Stop latency on the phone before switching.

**Models.** Bundle the frontend. On first launch reuse verified desktop cache or USB files, then download missing speech weights (about 249 MB). Allow cancellation and retry. Confirm metered Android transfers. Verify files and run inference before replacing a working model. Offer Android’s local Murmur model separately on first Polish request (about 1.05 GB).

**Key sync.** Pair by single-use QR or manual invitation with trusted-device approval. End-to-end encrypt only selected provider keys. A small Rust relay with SQLite cannot read or recover them. Never sync environment credentials or enable cloud editing through pairing. Support offline use, conflict resolution, rotation, deletion and revocation without restoring deleted keys.

**Delivery.** On a version bump on `main`, GitHub Actions publishes signed packages and signed metadata together from one revision. [Final download limits](scripts/check-bundle-sizes.mjs) are inclusive. Windows allows 8 MB, compressed macOS 10 MB and Android 17 MB, in decimal units. A missing or oversized file blocks the app release. Separate model downloads are excluded. Deploy the relay independently.

**Updates.** Share a numeric major.minor.patch version and an increasing build number. Check for compatible stable releases in the background and on demand. Show notes, size, Update and Later. One click starts verification and installation with normal OS confirmation. Verify signed metadata, identity, signer, size and digest. Reject downgrades. Protect active dictation and unsaved drafts. Preserve models, preferences, dictionary, keys and pairing. A failure leaves the working app available.
