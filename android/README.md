# Diktant on the POCO X7 Pro

## Dictate into other apps

On Android 13 and later, open **Diktant → Set up floating mic → Accessibility settings**. Under **Downloaded apps** or **Installed services**, choose **Diktant · Floating mic**, enable **Use service** and confirm the system prompt. You can turn it off from the same screen. Your usual keyboard stays active.

1. Tap a text field in another app. A green microphone appears. Drag it to either edge if it covers something.
2. Tap the mic and speak. The red timer continues through pauses. Tap the square to stop and insert the draft at the cursor. A selection is replaced. Tap **×** to discard instead.
3. Review before sending. If an app ignores the insertion, open **Diktant → Last dictation** to edit or copy it. The most recent completed floating draft stays in process memory until replaced or Android stops Diktant.

Moving the cursor or switching fields while speaking cancels the recording. A change after Stop prevents a pending draft from going to another field. The service skips passwords flagged by the app, numeric inputs, locked screens and Diktant’s own editor. Custom editors may not expose an input connection. Some single-line fields flatten line breaks.

The [accessibility input method](https://developer.android.com/reference/android/accessibilityservice/InputMethod) is enabled separately by the phone owner. Diktant uses [commitText](https://developer.android.com/reference/android/accessibilityservice/InputMethod.AccessibilityInputConnection) without reading surrounding text, retrieving screen contents, sending key events or using the clipboard. No transcript or microphone audio is logged. Only the mic position is saved as a preference.

For numbered lists, try “First buy milk, second call Helen, third check the build” or “Первое купить молоко, второе позвонить маме и третье проверить почту”. The formatter looks for ordered markers and leaves ambiguous pairs alone. For two items, say “First, … Second, …” with clear pauses or introduce a list.

### If the mic disappears on HyperOS

1. Unlock the phone and tap a regular text field outside Diktant. The keyboard should be open. The green mic starts near the right edge, about a third of the way down.
2. Open Diktant. **Floating mic · On** means Android connected the service. Return to the field or try **Settings → Search**. If only one app fails, its editor may lack a compatible text connection.
3. If **Reconnect mic** stays on screen, tap it and choose **Accessibility → Downloaded apps → Diktant · Floating mic**. Switch the service off and back on. The separate Accessibility shortcut is optional.
4. On HyperOS, leave Diktant in Recents. If the problem recurs, **App info → Power → No restrictions** may help with background suspension. This may increase battery use. Choose **Battery saver (recommended)** to revert.

Two failures occurred on the POCO with 0.2.1. HyperOS froze the process and delivered queued input callbacks when the app reopened. Separately, `SwipeUpClean` killed the process and left the service enabled but disconnected. Reopening the app alone did not repair that connection.

To diagnose over USB, compare `adb -d shell pidof app.diktant` with the frozen processes in `adb -d shell dumpsys greezer`. Check the latest entry in `adb -d shell dumpsys activity exit-info app.diktant` and the live service in `adb -d shell dumpsys activity services app.diktant`. With a normal text field focused, look for a visible `Diktant microphone` window in `adb -d shell dumpsys window windows`. No personal audio or text is required.

## Standalone mode

Open **Diktant**, wait for **Record**, speak in Russian, English or both, then tap **Stop**. Tap the draft to edit it. **Copy** puts the text on the Android clipboard for you to paste. Nothing is sent automatically.

**Record** starts another take. **Cancel** returns to the previous draft. **Original** restores the raw transcript and **Undo** goes back one change. **Polish** loads the editor on demand. Typing cancels a pending rewrite. Check names and numbers before pasting. A take ends at five minutes or when the app leaves the foreground. Copy important text before closing the app. Drafts and undo history live in memory only.

The app uses Kotlin views, WebRTC VAD, local GigaAM v4 E2E RNN-T INT8 via ONNX Runtime, and Murmur LFM3 1.7B Q4_0 via llama.cpp. The only runtime permission prompt is for the microphone. While the user-enabled Accessibility service is connected, Diktant requests [foreground service status](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use) for the floating control. This can increase battery use. Recording still requires a tap. Turning off the service removes its foreground status. No laptop, account, VPN change or network connection is needed after provisioning. The debug APK and models are separate. Uninstalling or clearing app storage removes the models.

## Build and update

Run from the project root in PowerShell. Use Python 3.11 with the [Windows dependencies](../requirements.txt), JDK 21, Android SDK 36, NDK 29.0.14033849, `ANDROID_HOME`, and `adb` on PATH. The native CPU build targets this phone's ARM64 instruction set including i8mm. Keep the existing debug signing key for updates.

```powershell
# Only for a new checkout or empty model cache
uv venv --python 3.11 .venv
uv pip install -r requirements.txt
.\.venv\Scripts\python.exe -c "from speech import load_asr; load_asr(download=True)"
.\.venv\Scripts\python.exe -c "from huggingface_hub import hf_hub_download; hf_hub_download('satoshiNakomoroReal/murmur-cleanup','murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf',revision='4568426cc5992d3a4b2b307f7f4760db45ac1d52')"
.\android\setup.ps1

# Rebuild native libraries on first build or after changing native sources
.\android\native.ps1

# Kotlin changes only need the Gradle step
.\android\gradlew.bat -p android :app:assembleDebug
adb devices -l
.\.venv\Scripts\python.exe android/device.py install provision launch
```

Connect one authorized USB phone and check the model is `2412DPC0AG`. Tap **Install / Установить** promptly if HyperOS asks. The script updates in place, checks SHA-256 on both ends and reuses verified files after interruptions. Provisioning stores about 1.30 GB in app-private storage. For an update with intact models, use `install launch`. To repair missing models, use `provision launch`, then tap **Retry** if needed.

APK is at [app-debug.apk](app/build/outputs/apk/debug/app-debug.apk). The installed 0.2.2 build SHA-256 is `25afbe5e0236dec67a139af7a53772af4204aca97a585bda3595dd7971614e6a`.

## Phone checks

Copy any current draft before running instrumentation. It restarts Diktant. The UI test copies a synthetic sentence to the real clipboard. The mic test captures about 1.1 seconds and discards the frames. Keep the screen unlocked for these two checks. Expected answers stay on the PC in [golden](../golden/README.md).

```powershell
.\.venv\Scripts\python.exe android/tests.py smoke text batch editor floating
.\.venv\Scripts\python.exe android/tests.py mic ui
.\.venv\Scripts\python.exe android/tests.py realtime long five
.\.venv\Scripts\python.exe android/device.py launch
```

Reports are under `android/build/<suite>.json`. The optional `long` and `five` suites use the existing synthetic `.bench/long12016.wav` and `.bench/long30016.wav` files respectively, 16 kHz mono PCM16. The former replays at speech speed and the latter runs in batch.

### Floating mic availability 0.2.2 · 13 December 2026

After an in-place update the POCO connected the service again and reported `isForeground=true`. Removing Diktant’s single test task using Android’s task manager over USB left the same process connected. The microphone remained idle. This test does not reproduce every HyperOS launcher cleanup path.

### Floating mic 0.2.1 · 13 December 2026

The POCO passed 52 cleanup and 16 rewrite checks, 16 audio cases (15 matches and the known missing “the” in the roadmap clip) and six Polish checks. The three new spoken-list WAVs each returned three numbered lines. Raw recognition had one word error in 226 words. Batch processing took 6.25 s across all clips. Warm Polish took 1.22 s at the median.

The separate `floating` suite dispatches touch events through the mic panel, runs a WAV through recognition and tests insertion into an Android EditText. It checks selection replacement, cancellation, stale input sessions, duplicate results and excluded fields without turning on the system service. For a live check, activate the service, focus a blank multiline note, tap the mic, dictate a list and tap Stop. Verify that a second take cancels with **×**, that the mic can move to either side and that the note remains unsent.

In an isolated Android 16 emulator, a speech-only x86_64 test build used synthetic PCM frames in place of live microphone samples. The service inserted the numbered list into Android Settings search with the keyboard open. This test also exercised dragging and cancellation. The APK on the POCO uses ARM64 and the real microphone. Test recordings are separate from personal speech.

### Original standalone measurements on 13 December 2026

| Check | Result |
| --- | --- |
| Fixed WAV | Exact Russian wording and punctuation before cleanup. Friday corrected to Saturday. |
| Cleanup and rewrite decisions | 28/28 and 16/16 on device, including rejection of 15 700 → 17 700 |
| 13 synthetic clips | 12 matches and one allowed missing “the” in the roadmap clip. Raw word errors 1/199. Batch total 4.64 s. |
| Five minutes of synthetic audio | 66 segments, 472 words, 17.78 s in batch. This measures throughput only. |
| Polish | 2.72 s to load and perform the first short edit, 1.29 s warm median for six inputs. Five passed initially. A narrow plural agreement rule fixed the remaining Russian case, verified in the updated phone UI. |
| Updated app | Cold launch 424 ms to first display. Separate activity checks reached ready in 1.48–1.49 s. Microphone delivered 55 frames with signal. |
| Updated UI workflow | Copy, Original, Undo, cancellation, second take, Helen, 15 700, Polish and manual edit protection passed. Stop to draft was 582 ms on the second synthetic take fed at batch speed. |

The initial UI crashed when requesting system bar controls before attaching the window content. The updated build sets the controls afterward. The full baseline ran across the two builds. A separate host replay of the final Kotlin rules against the saved device outputs accepted 63/63 including the allowed variant, with Unicode word boundaries enabled to match Android. JDK 21 defaults differ for Cyrillic. All 38 Windows unit tests passed.

Next, run the full suite in one pass on the installed build and collect the 13 real-time latencies plus the two-minute replay. The single UI timing cannot establish a one-second guarantee. The microphone check measured signal only. Personal speech accuracy still needs a listening and transcription trial.
