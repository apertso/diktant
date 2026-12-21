# Diktant

**[Open-source](LICENSE) voice typing for Windows, Android and macOS. No subscription or weekly word limit.**

Mix English and Russian mid-sentence. Choose **GigaAM** to dictate offline without signing in.

> Давай перенесём design review на пятницу после обеда.
>
> [Hear the original](golden/audio/mixed-review.wav)

Offline recognition averaged **302 ms** from the last audio frame to raw text [across 16 synthetic clips on Windows](BUILD.md#offline-timing).

Azure transcribes audio in [65 languages](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/mai-transcribe#language-support). Watch Diktant type Spanish and English at the cursor.

[![Diktant inserts “Nos vemos a las 6. I'll bring the coffee.”](demo.gif)](demo.gif)

GigaAM with Groq cleanup sends only text. Azure and Groq use your API keys and may charge fees.

Add “git hub” → “GitHub” once. [Optional encrypted sync](BUILD.md#optional-google-drive-sync) shares your dictionary, settings and saved keys across devices. Dictations stay out of Google Drive.

<a name="build-from-source"></a>
**[Build from source](BUILD.md)** · [Benchmarks](golden/results/README.md)
