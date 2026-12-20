# Diktant

**Multilingual voice typing for Windows, Android and macOS.**

Press a shortcut or tap the mic. Speak, switch languages mid-sentence, then stop to insert the text at your cursor.

We chose **Microsoft MAI-Transcribe 2.5 Clean on Azure** as the default for its accuracy in our dictation tests. It detects the language automatically, supports [65 languages](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/mai-transcribe) and removes fillers as it transcribes.

[![Diktant inserting a message in Spanish and English at the cursor](demo.gif)](demo.gif)

To use Azure, open **Settings** on desktop or **Speech settings** on Android. Enter your Azure resource name or Foundry project URL and your API key. Azure charges may apply.

- **Offline option.** [GigaAM v4](https://github.com/salute-developers/GigaAM) runs locally and takes over if Azure is unavailable or unconfigured. It supports fewer languages.
- **Safe insertion.** Diktant checks the active field on Windows and Android and the active app on macOS. It never presses Send.
- **Optional editing.** Use Ollama or Groq on desktop or edit on-device on Android. The original transcript stays available.

**[Build from source](#build-from-source)** · [Benchmarks](golden/results/README.md)

## Platforms

- **Windows 10/11:** Diktant Lite, a single native executable.
- **Android 11+ (ARM64):** a recorder, plus an optional floating mic for other apps.
- **macOS 14+ (Apple silicon):** a menu bar app, in early development.

## Privacy

- **Azure** receives audio after you stop. Cancel before stopping to discard the recording.
- **Groq** receives the transcript and editing instructions only when you select Groq cleanup. It receives no audio.
- **Local dictation** uses GigaAM with local editing or editing turned off. Native apps download GigaAM for offline use and fallback.
- **Storage and sync.** History and dictionaries stay on your device. Set up Azure separately on each device. Optional desktop sync covers only the Groq key. Apps also connect for model downloads and updates.

## Development

### Build from source

**Windows** needs Rust (stable). The result is `lite\target\release\DiktantLite.exe`.

```powershell
cd lite
cargo build --release -p diktant-lite
```

**macOS** needs Rust and Xcode.

```sh
bash lite/macos/build.sh
```

**Android** needs Rust, JDK 17+, SDK 36 and NDK 29.0.14033849.

```powershell
.\android\setup.ps1
.\android\native.ps1
.\android\gradlew.bat -p android assembleRelease
```

**Benchmarks and regression tools** (`golden.cmd`, `benchmark_*.py`) need Python 3.11 and uv.

```powershell
uv venv --python 3.11 .venv
uv pip install -r requirements.txt
```

**Read recent dictations** from the running Windows app as JSON. History stays in memory and Quit clears it.

```powershell
.\diktant.ps1 --history 3
```

**Transcribe a clip** with the shared core. Convert it first with `ffmpeg -i input.wav -ac 1 -ar 16000 -c:a pcm_s16le sample.wav`.

```powershell
cd lite
cargo run --release -p diktant-core --example transcribe -- <model-dir> sample.wav
```

### Reference

- [Architecture](ARCHITECTURE.md): the pipeline, a map of the repository, and the [design rules](ARCHITECTURE.md#design-rules).
- [Benchmarks](golden/results/README.md): recognition and editing results, and the latency target.
- [Contributor guidelines](AGENTS.md): how dictation quality changes are made and evaluated.

### Contributing

Bug reports and pull requests are welcome. Tell us which languages and recognizer you used, what you said and what Diktant produced. Please anonymize names and numbers.

Diktant is [MIT licensed](LICENSE). Downloaded models keep their own licenses.
