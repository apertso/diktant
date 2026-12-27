<h1 align="center">Diktant</h1>

<p align="center">
  <strong>Switch languages and correct yourself in the same breath.</strong><br>
  Open-source voice typing for Windows, macOS and Android.
</p>

<p align="center">
  <a href="site/public/demo.gif"><img src="site/public/demo.gif" width="800" alt="Diktant turns “Hola, Ana. We land at six… sorry, seven.” into “Hola, Ana. We land at seven.” and uses a saved spelling for GitHub in an English and French message."></a>
</p>

🎙️ **Dictate and clean up text for free.** No account, subscription or weekly word limit.

For the best quality, we recommend Azure for speech recognition and Groq for text cleanup. **Bring your own API key (BYOK)** for either service or both. Provider fees may apply.

- 🔒 **Private by default.** When you dictate offline, your audio stays on your device.
- 🌍 **14 languages offline.** Cohere Nano automatically detects which language you’re speaking.
- ☁️ **[65 languages online](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/mai-transcribe#language-support).** Use your own Azure key and pay as you go.
- ✨ **Text cleanup.** Remove false starts, fix punctuation and turn spoken lists into numbered steps.
- 🔄 **Encrypted sync.** Save a tricky spelling on your phone and use it on your laptop. Diktant never syncs recordings or transcripts.

### ⚡ Small and fast

| Windows | macOS | Android |
|:---:|:---:|:---:|
| 7.9 MB | 3.4 MB | 5.5 MB |

App sizes are approximate. Diktant downloads offline models separately.

In a Windows benchmark with 16 synthetic clips, GigaAM finished transcribing an average of **302 ms** after each clip ended.

### Choose how you dictate

|  | GigaAM v4 | Cohere Nano | Azure |
|---|:---:|:---:|:---:|
| Offline | ✅ | ✅ | — |
| Languages | 2 | 14 | 65 |
| Cost | Free | Free | Pay as you go |
| Model download | 249 MB | 573–590 MB | None |

Choose a model in **Settings → Speech recognition**.

<details>
<summary>Supported languages and hardware</summary>

**GigaAM v4** supports Russian and English.

**[Cohere Nano](https://huggingface.co/gn64/cohere-transcribe-2-nano-onnx-int8)** automatically detects Arabic, Chinese, Dutch, English, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish and Vietnamese.

The one-time Cohere download is about **573 MB** on Android ARM64 and Apple silicon Macs, or **590 MB** on Windows x64 including ONNX Runtime.

</details>

### Choose how you clean up text

|  | Gemma 4 E2B | Murmur LFM3 | Groq |
|---|:---:|:---:|:---:|
| Offline | ✅ | ✅ | — |
| Platforms | Windows, macOS | Android | All three |
| Cost | Free | Free | Fees may apply |
| Model download | 4.6–7.5 GB | 1.05 GB | None |

Choose an editor or turn AI editing off in **Settings → Text cleanup**.

<details>
<summary>Cleanup models and requirements</summary>

**[Gemma 4 E2B](https://ollama.com/library/gemma4:e2b)** runs through Ollama on Windows and macOS. The download size depends on the Ollama model format.

**Murmur LFM3 1.7B** runs on supported Android phones. Select **On this phone** to download it.

**Groq** uses Qwen 3.8 27B and requires your own API key. Pair it with GigaAM or Cohere Nano to send just the transcript for cleanup while keeping your audio on your device.

</details>

> 🎙️ **You say** “Hola, Ana. We land at six… sorry, seven.”<br>
> ✨ **Diktant writes** “Hola, Ana. We land at seven.”

[Build and run](docs/BUILD.md) · [Architecture](docs/ARCHITECTURE.md) · [Benchmark results](evals/results/README.md)
