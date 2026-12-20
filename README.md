# Diktant

Offline dictation for Russian and English, even in the same sentence.

Press a shortcut, speak, and the text appears at your cursor. Switch languages mid-sentence, as in «Напиши Алексу, что meeting переносится на Friday».

[![The Diktant bar while recording](desktop/recording.png)](desktop/recording.png)

*The floating bar while you dictate on Windows. [Open the screenshot](desktop/recording.png).*

- **Local recognition.** [GigaAM v4](https://github.com/salute-developers/GigaAM) runs on your CPU. No account and no audio uploads.
- **Safe insertion.** Text goes only into the field where you started. If focus moves, Diktant offers Copy instead. It never presses Send and restores your clipboard.
- **Optional cleanup.** Fix punctuation, false starts and self-corrections on your device with Ollama, or with Groq using your own key. The original transcript is always kept.

**[Build from source](#build-from-source)** · [Benchmarks](golden/results/README.md)

## Platforms

- **Windows 10/11:** Diktant Lite, a single native executable.
- **Android 11+ (ARM64):** a recorder, plus an optional floating mic for other apps.
- **macOS 14+ (Apple silicon):** a menu bar app, in early development.

## Privacy

- **Audio stays on your device.** Recognition, history and your dictionary are all local.
- **Groq is opt-in.** If you turn on Groq cleanup, only the current transcript is sent to Groq, together with the editing instructions. Audio is never sent.
- **Other connections:** downloading the speech model once, checking for updates, and optional key sync. Key sync stores provider keys end-to-end encrypted, and the relay can't read them.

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

**Legacy Python desktop (Windows)** needs Python 3.11 and uv.

```powershell
uv venv --python 3.11 .venv
uv pip install -r requirements-windows.txt
.\diktant.cmd --setup
.\install-desktop.ps1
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

Bug reports and pull requests are welcome, especially from people who mix Russian and English. The most useful report shows what you said and what Diktant produced. Please anonymize names and numbers.

Diktant is [MIT licensed](LICENSE). Downloaded models keep their own licenses.
