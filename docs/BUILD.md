# Build and run Diktant

Run these commands from the repository root with stable Rust installed. Choose the platform you want to build.

## Windows 10 and 11

Use the MSVC Rust toolchain and Visual Studio C++ Build Tools.

```powershell
cargo build --locked --release -p diktant
.\target\release\Diktant.exe
```

The first launch installs Diktant for your Windows user. Pass `--portable` to run it in place. The default shortcut is **Ctrl + Win**.

## Android 11 or later

Build for ARM64 from Windows with PowerShell, JDK 17, Python, uv and the Android SDK. Set `ANDROID_HOME` and install SDK platform 36 and NDK 29.0.14206865.

```powershell
rustup target add aarch64-linux-android
.\android\setup.ps1
.\android\native.ps1
.\android\gradlew.bat -p android assembleRelease
```

Install `android/app/build/outputs/apk/release/app-release.apk`. The built-in recorder works on Android 11 and later. The optional floating mic for typing into other apps requires Android 13 or later.

## macOS 14 or later

The menu bar app is in early development. On an Apple silicon Mac with Xcode installed, run the following commands.

```sh
rustup target add aarch64-apple-darwin
bash macos/build.sh
open target/macos/Diktant.app
```

Allow microphone access for recording and Accessibility access for pasting.

## Choose where speech and text go

For offline dictation in English and Russian, select [GigaAM v4](https://huggingface.co/ai-sage/GigaAM-v4) in Settings and leave text cleanup off. The [speech model](../core/assets/gigaam-v4.json) needs a one-time download of about 249 MB. Desktop users can also run cleanup locally with Ollama and `gemma4:e2b`.

For more languages, enter your Azure resource name or Foundry project URL and API key in Settings. Diktant sends audio to Microsoft after you stop. Cancel before stopping to discard the take. On Windows, a failed Azure recording can be retried from Home. On Android and macOS, GigaAM provides offline fallback.

Groq cleanup is optional and receives the transcript and editing instructions only. You can combine it with local recognition to keep audio on your device. Check [Azure speech pricing](https://azure.microsoft.com/en-us/pricing/details/speech/) and [Groq model pricing](https://console.groq.com/docs/model/qwen/qwen3.8-27b) before enabling cloud processing.

Windows and Android check the original input field before insertion. macOS checks the frontmost app. Diktant leaves sending to you.

## Optional Google Drive sync

Sync shares the dictionary, saved provider keys, Azure resource and preferences between linked devices. Diktant encrypts this data before upload. Audio and dictation history stay out of Drive. Check the recognition and cleanup choices after syncing because they affect which providers receive future dictations.

For a desktop build without bundled Google OAuth credentials, put the Desktop app OAuth file in Diktant’s settings folder as `google-client.json`. Use `%APPDATA%\Diktant` on Windows or `~/Library/Application Support/Diktant` on macOS. Android uses Google Play services for authorization.

## Tests and troubleshooting

On Windows, run the core and app tests with `cargo test --locked -p diktant-core -p diktant`. To inspect the running app, use PowerShell.

```powershell
.\diktant.ps1 --status
.\diktant.ps1 --history 3
```

History contains dictated text and stays in memory until you quit. Compare `original`, `text`, `issue` and `timings` to diagnose a missed edit. Remove personal details before reporting a problem.

To transcribe a file offline with the shared core, use a 16 kHz mono PCM16 WAV and the folder containing the downloaded model files.

```powershell
ffmpeg -i input.wav -ac 1 -ar 16000 -c:a pcm_s16le sample.wav
$revision = (Get-Content -Raw core/assets/gigaam-v4.json | ConvertFrom-Json).revision
$model = Join-Path $env:LOCALAPPDATA "Diktant\models\$revision"
cargo run --locked --release -p diktant-core --example transcribe -- $model sample.wav
```

The [evaluation tools](../evals) use Python 3.11 and uv. Run them from the repository root. The Python benchmarks use the [reference implementation](../evals/reference).

```powershell
uv venv --python 3.11 .venv
uv pip install -r evals/requirements.txt
.\.venv\Scripts\python.exe -m unittest
.\evals\golden.cmd --text-only
.\.venv\Scripts\python.exe -m evals.benchmarks.benchmark_editors --help
```

See the [benchmark reports](../evals/results/README.md), [architecture](ARCHITECTURE.md) and [contributor guidelines](../AGENTS.md). Diktant’s code uses the [MIT license](../LICENSE). Downloaded models have their own licenses.

## Offline timing

On 21 December 2026, the Windows release build of Diktant’s Rust core averaged **302 ms** from the final audio frame to the raw transcript. The median was 336 ms and the slowest result was 586 ms. This was one run on an Intel Core i7-1165G7 with GigaAM v4 INT8 already loaded. The one-second target is for a usable draft after Stop. This test excludes microphone shutdown, model loading, editing, focus checks and paste.

We replayed all [16 synthetic clips](../evals/fixtures/audio.json) in [filename order](../evals/fixtures/audio) at speaking speed. The [core](../core/src/session.rs) can recognize completed phrases during pauses. Three clips finished in under 1 ms after the final frame because recognition had already caught up. Trailing silence affects these measurements.

| Clips | Time to finish each transcript in ms |
| --- | --- |
| English | 0, 0, 0, 275, 275, 586, 316 |
| Mixed | 245, 396, 479 |
| Russian | 501, 356, 248, 386, 397, 375 |

The [transcribe example](../core/examples/transcribe.rs) normally queues frames as fast as possible. To reproduce the timed replay, use its model warmup and replace the frame loop in a local copy with the following code. Pass the WAV files in alphabetical order and average the printed `after stop` values.

```rust
for (i, frame) in pcm.chunks(diktant_core::session::FRAME).enumerate() {
    let due = std::time::Duration::from_millis(20 * (i as u64 + 1));
    std::thread::sleep(due.saturating_sub(started.elapsed()));
    s.add(frame);
}
```
